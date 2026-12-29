//! Routing rule helpers: sanitization, built-in regional presets and
//! import/export (text and JSON).

use crate::model::{
    RoutingPreset, RoutingRule, RoutingSettings, RuleType, stable_id,
};

fn split_ws_csv(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c == '\n' || c == '\r' || c.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn dedupe_keep_order(items: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        if !item.is_empty() && !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

fn flatten_list(values: &[String], regex_like: bool) -> Vec<String> {
    let mut out = Vec::new();
    for v in values {
        if regex_like {
            let t = v.trim();
            if !t.is_empty() {
                out.push(t.to_string());
            }
        } else {
            out.extend(split_ws_csv(v));
        }
    }
    dedupe_keep_order(out)
}

fn strip_prefix_ci<'a>(value: &'a str, prefix: &str) -> &'a str {
    if value.len() >= prefix.len()
        && value[..prefix.len()].eq_ignore_ascii_case(prefix)
    {
        &value[prefix.len()..]
    } else {
        value
    }
}

/// Normalize a port list entry to canonical `a-b` range or single port string.
/// Returns `None` for invalid values.
pub fn normalize_port_token(token: &str) -> Option<String> {
    let t = token.trim();
    if t.is_empty() {
        return None;
    }
    let (lo, hi) = if let Some((a, b)) = t.split_once('-').or_else(|| t.split_once(':')) {
        let lo: u32 = a.trim().parse().ok()?;
        let hi: u32 = b.trim().parse().ok()?;
        if lo == 0 || hi == 0 || lo > 65_535 || hi > 65_535 || hi < lo {
            return None;
        }
        if lo == hi {
            return Some(lo.to_string());
        }
        (lo, hi)
    } else {
        let p: u32 = t.parse().ok()?;
        if p == 0 || p > 65_535 {
            return None;
        }
        return Some(p.to_string());
    };
    Some(format!("{lo}-{hi}"))
}

fn sanitize_ports(values: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for raw in values {
        for token in raw.split(|c: char| c == ',' || c == '\n' || c == '\r' || c.is_whitespace()) {
            if let Some(p) = normalize_port_token(token)
                && !out.contains(&p)
            {
                out.push(p);
            }
        }
    }
    out
}

pub fn normalize_network(text: &str) -> String {
    let mut tcp = false;
    let mut udp = false;
    for tok in text.split(|c: char| c == ',' || c == ' ' || c == '/' || c == '\t') {
        match tok.trim().to_ascii_lowercase().as_str() {
            "tcp" => tcp = true,
            "udp" => udp = true,
            _ => {}
        }
    }
    match (tcp, udp) {
        (true, true) => "tcp,udp".to_string(),
        (true, false) => "tcp".to_string(),
        (false, true) => "udp".to_string(),
        _ => String::new(),
    }
}

pub fn normalize_inbound_tag(tag: &str) -> String {
    let t = tag.trim().to_ascii_lowercase();
    match t.as_str() {
        "" => String::new(),
        "mixed-in" | "mixed" | "local" | "socks5" | "socks1" => "socks".to_string(),
        "second" | "socks-2" => "socks2".to_string(),
        "lan" | "socks-3" => "socks3".to_string(),
        "tunnel" => "tun".to_string(),
        _ => t,
    }
}

fn sanitize_inbound_tags(values: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for raw in values {
        for tok in raw.split(|c: char| c == ',' || c == '\n' || c == '\r' || c.is_whitespace()) {
            let tag = normalize_inbound_tag(tok);
            if !tag.is_empty() && !out.contains(&tag) {
                out.push(tag);
            }
        }
    }
    out
}

pub fn sanitize_rule(rule: &mut RoutingRule) {
    rule.remark = rule.remark.trim().to_string();
    rule.domain_full = dedupe_keep_order(
        flatten_list(&rule.domain_full, false)
            .into_iter()
            .map(|d| strip_prefix_ci(&d, "full:").to_string())
            .filter(|d| !d.is_empty())
            .collect(),
    );
    rule.domain_suffix = dedupe_keep_order(
        flatten_list(&rule.domain_suffix, false)
            .into_iter()
            .map(|d| strip_prefix_ci(&d, "domain:").to_string())
            .filter(|d| !d.is_empty())
            .collect(),
    );
    rule.domain_keyword = dedupe_keep_order(
        flatten_list(&rule.domain_keyword, false)
            .into_iter()
            .map(|d| strip_prefix_ci(&d, "keyword:").to_string())
            .filter(|d| !d.is_empty())
            .collect(),
    );
    rule.domain_regex = dedupe_keep_order(
        flatten_list(&rule.domain_regex, true)
            .into_iter()
            .map(|d| strip_prefix_ci(&d, "regexp:").to_string())
            .map(|d| strip_prefix_ci(&d, "regex:").to_string())
            .filter(|d| !d.is_empty())
            .collect(),
    );
    rule.geosite = dedupe_keep_order(
        flatten_list(&rule.geosite, false)
            .into_iter()
            .map(|d| strip_prefix_ci(&d, "geosite:").to_string())
            .filter(|d| !d.is_empty())
            .collect(),
    );
    rule.ip_cidr = flatten_list(&rule.ip_cidr, false);
    rule.geoip = dedupe_keep_order(
        flatten_list(&rule.geoip, false)
            .into_iter()
            .map(|d| strip_prefix_ci(&d, "geoip:").to_string())
            .filter(|d| !d.is_empty())
            .collect(),
    );
    rule.ip_ext = dedupe_keep_order(
        flatten_list(&rule.ip_ext, false)
            .into_iter()
            .map(|d| strip_prefix_ci(&d, "ext:").to_string())
            .filter(|d| !d.is_empty())
            .collect(),
    );
    rule.ports = sanitize_ports(&rule.ports);
    rule.source_ports = sanitize_ports(&rule.source_ports);
    rule.network = normalize_network(&rule.network);
    rule.protocol = dedupe_keep_order(
        flatten_list(&rule.protocol, false)
            .into_iter()
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .collect(),
    );
    rule.inbound_tags = sanitize_inbound_tags(&rule.inbound_tags);
    rule.process_name = dedupe_keep_order(
        flatten_list(&rule.process_name, false)
            .into_iter()
            .map(|p| p.trim().to_string())
            .collect(),
    );
    rule.source_ip = flatten_list(&rule.source_ip, false);
    rule.outbound = {
        let o = rule.outbound.trim();
        if o.is_empty() {
            "proxy".to_string()
        } else if o.eq_ignore_ascii_case("direct") {
            "direct".to_string()
        } else if o.eq_ignore_ascii_case("block") || o.eq_ignore_ascii_case("reject") {
            "block".to_string()
        } else if o.eq_ignore_ascii_case("proxy") {
            "proxy".to_string()
        } else {
            o.to_string()
        }
    };
    rule.id = rule.id.trim().to_string();
    rule.assign_id();
}

pub fn sanitize_rules(rules: Vec<RoutingRule>) -> Vec<RoutingRule> {
    let mut out: Vec<RoutingRule> = Vec::new();
    for mut rule in rules {
        sanitize_rule(&mut rule);
        let base = rule.id.clone();
        let mut n = 2usize;
        while out.iter().any(|r| r.id == rule.id) {
            rule.id = format!("{base}-{n}");
            n += 1;
        }
        out.push(rule);
    }
    out
}

pub fn canonical_xray_routing_strategy(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "ipifnonmatch" | "ip_if_non_match" | "ip-if-non-match" => "IPIfNonMatch".to_string(),
        "ipondemand" | "ip_on_demand" | "ip-on-demand" => "IPOnDemand".to_string(),
        _ => "AsIs".to_string(),
    }
}

pub fn canonical_singbox_strategy(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "prefer_ipv6" | "prefer-ipv6" | "ipv6" => "prefer_ipv6".to_string(),
        "ipv4_only" | "ipv4-only" | "ipv4" => "ipv4_only".to_string(),
        "ipv6_only" | "ipv6-only" => "ipv6_only".to_string(),
        _ => "prefer_ipv4".to_string(),
    }
}

pub fn canonical_xray_freedom_strategy(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "useip" | "use_ip" | "use-ip" => "UseIP".to_string(),
        "useipv4" | "use_ipv4" | "use-ipv4" => "UseIPv4".to_string(),
        "useipv6" | "use_ipv6" | "use-ipv6" => "UseIPv6".to_string(),
        _ => "AsIs".to_string(),
    }
}

pub fn canonical_singbox_optional_strategy(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "prefer_ipv4" | "prefer-ipv4" => "prefer_ipv4".to_string(),
        "prefer_ipv6" | "prefer-ipv6" => "prefer_ipv6".to_string(),
        "ipv4_only" | "ipv4-only" => "ipv4_only".to_string(),
        "ipv6_only" | "ipv6-only" => "ipv6_only".to_string(),
        _ => String::new(),
    }
}

/// Sanitize routing settings in place. `reserved_ports` (mixed + API ports)
/// are cleared from the optional second/LAN ports to avoid collisions.
pub fn sanitize_routing(r: &mut RoutingSettings, reserved_ports: &[u16]) {
    r.rules = sanitize_rules(std::mem::take(&mut r.rules));
    r.default_outbound = {
        let o = r.default_outbound.trim();
        if o.is_empty() {
            "proxy".to_string()
        } else if o.eq_ignore_ascii_case("direct") {
            "direct".to_string()
        } else if o.eq_ignore_ascii_case("block") || o.eq_ignore_ascii_case("reject") {
            "block".to_string()
        } else if o.eq_ignore_ascii_case("proxy") {
            "proxy".to_string()
        } else {
            o.to_string()
        }
    };
    r.routing_domain_strategy_xray =
        canonical_xray_routing_strategy(&r.routing_domain_strategy_xray);
    r.routing_domain_strategy_singbox =
        canonical_singbox_strategy(&r.routing_domain_strategy_singbox);
    r.freedom_domain_strategy_xray =
        canonical_xray_freedom_strategy(&r.freedom_domain_strategy_xray);
    r.freedom_domain_strategy_singbox =
        canonical_singbox_optional_strategy(&r.freedom_domain_strategy_singbox);
    r.geo_source_url = r.geo_source_url.trim().to_string();
    r.srs_source_url = r.srs_source_url.trim().to_string();
    r.route_rules_template_source_url = r.route_rules_template_source_url.trim().to_string();
    r.geo_update_interval_hours = r.geo_update_interval_hours.min(8760);
    r.preset = RoutingPreset::from_tag(&r.preset).tag().to_string();
    r.custom_ruleset_path_singbox = r.custom_ruleset_path_singbox.trim().to_string();
    r.custom_ruleset_path_xray = r.custom_ruleset_path_xray.trim().to_string();
    if r.second_port != 0 && reserved_ports.contains(&r.second_port) {
        r.second_port = 0;
    }
    if r.lan_port != 0
        && (reserved_ports.contains(&r.lan_port) || r.lan_port == r.second_port)
    {
        r.lan_port = 0;
    }
}

/// Built-in regional rule templates (v2rayN-style Default / China / Iran / Russia).
pub fn preset_rules(preset: RoutingPreset) -> Vec<RoutingRule> {
    let mut rules = vec![
        {
            let mut r = RoutingRule::new("Bypass LAN and loopback", "direct");
            r.ip_cidr = vec![
                "127.0.0.0/8".into(),
                "10.0.0.0/8".into(),
                "172.16.0.0/12".into(),
                "192.168.0.0/16".into(),
                "169.254.0.0/16".into(),
                "::1/128".into(),
                "fc00::/7".into(),
                "fe80::/10".into(),
            ];
            r
        },
        {
            let mut r = RoutingRule::new("Block ads (geosite)", "block");
            r.geosite = vec!["category-ads-all".into()];
            r
        },
    ];
    match preset {
        RoutingPreset::Default => {}
        RoutingPreset::China => {
            let mut r = RoutingRule::new("Direct China domains", "direct");
            r.geosite = vec!["cn".into(), "geolocation-cn".into()];
            rules.push(r);
            let mut ip = RoutingRule::new("Direct China IPs", "direct");
            ip.geoip = vec!["cn".into()];
            rules.push(ip);
        }
        RoutingPreset::Iran => {
            let mut r = RoutingRule::new("Direct Iran domains", "direct");
            r.geosite = vec!["ir".into()];
            rules.push(r);
            let mut ip = RoutingRule::new("Direct Iran IPs", "direct");
            ip.geoip = vec!["ir".into()];
            rules.push(ip);
        }
        RoutingPreset::Russia => {
            let mut r = RoutingRule::new("Direct Russia domains", "direct");
            r.geosite = vec!["ru".into(), "category-gov-ru".into()];
            rules.push(r);
            let mut ip = RoutingRule::new("Direct Russia IPs", "direct");
            ip.geoip = vec!["ru".into()];
            rules.push(ip);
        }
    }
    sanitize_rules(rules)
}

fn export_rule_line(r: &RoutingRule) -> String {
    let mut parts: Vec<String> = vec![
        format!("type={}", r.rule_type.tag()),
        format!("outbound={}", r.outbound.trim()),
        format!("enabled={}", r.enabled),
    ];
    if !r.remark.trim().is_empty() {
        parts.push(format!("remark={}", r.remark.trim().replace('|', "/")));
    }
    for (key, items) in [
        ("domain_full", &r.domain_full),
        ("domain_suffix", &r.domain_suffix),
        ("domain_keyword", &r.domain_keyword),
        ("domain_regex", &r.domain_regex),
        ("geosite", &r.geosite),
        ("ip_cidr", &r.ip_cidr),
        ("geoip", &r.geoip),
        ("ip_ext", &r.ip_ext),
        ("ports", &r.ports),
        ("source_ports", &r.source_ports),
    ] {
        if !items.is_empty() {
            parts.push(format!("{key}={}", items.join(",")));
        }
    }
    if !r.network.trim().is_empty() {
        parts.push(format!("network={}", r.network.trim()));
    }
    for (key, items) in [
        ("protocol", &r.protocol),
        ("inbound_tags", &r.inbound_tags),
        ("process_name", &r.process_name),
        ("source_ip", &r.source_ip),
    ] {
        if !items.is_empty() {
            parts.push(format!("{key}={}", items.join(",")));
        }
    }
    parts.join(" | ")
}

/// Export rules as one line per rule (`key=value | key=value …`).
pub fn export_rules_text(rules: &[RoutingRule]) -> String {
    rules
        .iter()
        .map(export_rule_line)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Export rules as pretty JSON (array).
pub fn export_rules_json(rules: &[RoutingRule]) -> Result<String, String> {
    serde_json::to_string_pretty(rules).map_err(|e| e.to_string())
}

fn parse_rule_line(line: &str) -> Result<RoutingRule, String> {
    let mut rule = RoutingRule::default();
    let mut recognized = false;
    for part in line.split('|') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((key, value)) = part.split_once('=') else {
            return Err(format!("expected key=value in rule: {part}"));
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        recognized = true;
        match key.as_str() {
            "type" | "rule_type" => rule.rule_type = RuleType::from_tag(value),
            "outbound" | "outbound_tag" | "target" => rule.outbound = value.to_string(),
            "enabled" => {
                rule.enabled = !matches!(
                    value.to_ascii_lowercase().as_str(),
                    "false" | "0" | "no" | "off"
                )
            }
            "remark" | "name" => rule.remark = value.to_string(),
            "domain_full" | "domain" => rule.domain_full.push(value.to_string()),
            "domain_suffix" | "suffix" => rule.domain_suffix.push(value.to_string()),
            "domain_keyword" | "keyword" => rule.domain_keyword.push(value.to_string()),
            "domain_regex" | "regex" => rule.domain_regex.push(value.to_string()),
            "geosite" => rule.geosite.push(value.to_string()),
            "ip_cidr" | "ip" => rule.ip_cidr.push(value.to_string()),
            "geoip" => rule.geoip.push(value.to_string()),
            "ip_ext" | "ext" => rule.ip_ext.push(value.to_string()),
            "ports" | "port" => rule.ports.push(value.to_string()),
            "source_ports" | "source_port" | "sourceport" => {
                rule.source_ports.push(value.to_string())
            }
            "network" => rule.network = value.to_string(),
            "protocol" | "proto" => rule.protocol.push(value.to_string()),
            "inbound_tags" | "inbound" | "inbound_tag" => {
                rule.inbound_tags.push(value.to_string())
            }
            "process_name" | "process" => rule.process_name.push(value.to_string()),
            "source_ip" | "source" => rule.source_ip.push(value.to_string()),
            _ => return Err(format!("unknown rule field: {key}")),
        }
    }
    if !recognized {
        return Err("empty rule line".to_string());
    }
    sanitize_rule(&mut rule);
    Ok(rule)
}

/// Parse rules imported from clipboard/file/URL: either a JSON array/object or
/// the line-based `key=value | key=value` format produced by
/// [`export_rules_text`].
pub fn parse_rules_text(text: &str) -> Result<Vec<RoutingRule>, String> {
    let trimmed = text.trim().trim_start_matches('\u{feff}');
    if trimmed.is_empty() {
        return Err("no rules found in input".to_string());
    }
    if trimmed.starts_with('[') || trimmed.starts_with('{') {
        let value: serde_json::Value =
            serde_json::from_str(trimmed).map_err(|e| format!("invalid JSON: {e}"))?;
        let value = if value.is_object() && value.get("rules").is_some() {
            value.get("rules").cloned().unwrap_or(value)
        } else {
            value
        };
        let rules: Vec<RoutingRule> = if value.is_array() {
            serde_json::from_value(value).map_err(|e| format!("invalid rules JSON: {e}"))?
        } else {
            vec![
                serde_json::from_value(value).map_err(|e| format!("invalid rule JSON: {e}"))?
            ]
        };
        return Ok(sanitize_rules(rules));
    }
    let mut out = Vec::new();
    for (idx, line) in trimmed.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let rule = parse_rule_line(line)
            .map_err(|e| format!("line {}: {e}", idx + 1))?;
        out.push(rule);
    }
    if out.is_empty() {
        return Err("no rules found in input".to_string());
    }
    Ok(sanitize_rules(out))
}

/// Unique id helper for newly created rules whose seed would collide.
pub fn unique_rule_id(seed: &str, existing: &[RoutingRule]) -> String {
    let base = stable_id("r", seed);
    if !existing.iter().any(|r| r.id == base) {
        return base;
    }
    let mut n = 2usize;
    loop {
        let candidate = format!("{base}-{n}");
        if !existing.iter().any(|r| r.id == candidate) {
            return candidate;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_trims_normalizes_and_dedupes() {
        let mut r = RoutingSettings {
            rules: vec![
                RoutingRule {
                    id: String::new(),
                    domain_full: vec!["full:A.example".into(), "A.example".into()],
                    domain_suffix: vec!["domain:b.example, c.example".into()],
                    domain_regex: vec!["regex:^a{1,3}$".into()],
                    geosite: vec!["geosite:cn".into(), "cn".into()],
                    geoip: vec!["geoip:cn".into()],
                    ip_ext: vec!["ext:/tmp/geo.dat:cn".into()],
                    ports: vec!["80,1000-2000".into(), "99999".into()],
                    source_ports: vec!["2000:3000".into()],
                    network: "TCP, udp".into(),
                    protocol: vec!["HTTP, tls".into()],
                    inbound_tags: vec!["mixed-in,second,lan,tun".into()],
                    process_name: vec!["curl".into(), "Curl".into()],
                    source_ip: vec!["192.168.1.0/24".into()],
                    outbound: " DIRECT ".into(),
                    ..RoutingRule::default()
                },
                RoutingRule {
                    id: String::new(),
                    domain_keyword: vec!["ads".into()],
                    outbound: "".into(),
                    ..RoutingRule::default()
                },
            ],
            second_port: 20808,
            lan_port: 20809,
            routing_domain_strategy_xray: "ipifnonmatch".into(),
            routing_domain_strategy_singbox: "IPv6_Only".into(),
            freedom_domain_strategy_xray: "useipv4".into(),
            freedom_domain_strategy_singbox: "prefer_ipv6".into(),
            ..RoutingSettings::default()
        };
        sanitize_routing(&mut r, &[20808, 20809]);
        let rule = &r.rules[0];
        assert_eq!(rule.domain_full, vec!["A.example"]);
        assert_eq!(rule.domain_suffix, vec!["b.example", "c.example"]);
        assert_eq!(rule.domain_regex, vec!["^a{1,3}$"]);
        assert_eq!(rule.geosite, vec!["cn"]);
        assert_eq!(rule.geoip, vec!["cn"]);
        assert_eq!(rule.ip_ext, vec!["/tmp/geo.dat:cn"]);
        assert_eq!(rule.ports, vec!["80", "1000-2000"]);
        assert_eq!(rule.source_ports, vec!["2000-3000"]);
        assert_eq!(rule.network, "tcp,udp");
        assert_eq!(rule.protocol, vec!["http", "tls"]);
        assert_eq!(rule.inbound_tags, vec!["socks", "socks2", "socks3", "tun"]);
        assert_eq!(rule.process_name, vec!["curl", "Curl"]);
        assert_eq!(rule.source_ip, vec!["192.168.1.0/24"]);
        assert_eq!(rule.outbound, "direct");
        assert!(!rule.id.is_empty());
        assert_eq!(r.rules[1].outbound, "proxy");
        assert_ne!(r.rules[0].id, r.rules[1].id);
        assert_eq!(r.second_port, 0);
        assert_eq!(r.lan_port, 0);
        assert_eq!(r.routing_domain_strategy_xray, "IPIfNonMatch");
        assert_eq!(r.routing_domain_strategy_singbox, "ipv6_only");
        assert_eq!(r.freedom_domain_strategy_xray, "UseIPv4");
        assert_eq!(r.freedom_domain_strategy_singbox, "prefer_ipv6");
    }

    #[test]
    fn presets_have_expected_rules_and_unique_ids() {
        for preset in RoutingPreset::ALL {
            let rules = preset_rules(preset);
            assert!(rules.len() >= 2);
            assert!(rules[0].ip_cidr.iter().any(|c| c == "192.168.0.0/16"));
            let mut ids: Vec<&str> = rules.iter().map(|r| r.id.as_str()).collect();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), rules.len());
            assert!(rules.iter().all(|r| r.enabled));
            if preset != RoutingPreset::Default {
                assert!(rules.iter().any(|r| r.geoip.len() == 1));
            }
        }
        assert_eq!(RoutingPreset::from_tag("CN"), RoutingPreset::China);
        assert_eq!(RoutingPreset::from_tag("russia").tag(), "russia");
    }

    #[test]
    fn text_and_json_roundtrip() {
        let mut r = RoutingRule::new("China sites", "direct");
        r.domain_suffix = vec!["example.cn".into()];
        r.geosite = vec!["cn".into()];
        r.ports = vec!["80".into(), "1000-2000".into()];
        r.inbound_tags = vec!["socks".into(), "tun".into()];
        r.network = "tcp,udp".into();
        r.protocol = vec!["http".into()];
        r.rule_type = RuleType::All;
        let rules = sanitize_rules(vec![r.clone()]);
        let text = export_rules_text(&rules);
        assert!(text.contains("domain_suffix=example.cn"));
        assert!(text.contains("network=tcp,udp"));
        let back = parse_rules_text(&text).unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].domain_suffix, vec!["example.cn"]);
        assert_eq!(back[0].geosite, vec!["cn"]);
        assert_eq!(back[0].ports, vec!["80", "1000-2000"]);
        assert_eq!(back[0].inbound_tags, vec!["socks", "tun"]);
        assert_eq!(back[0].network, "tcp,udp");
        assert_eq!(back[0].rule_type, RuleType::All);
        assert_eq!(back[0].remark, "China sites");
        assert_eq!(back[0].outbound, "direct");

        let json = export_rules_json(&rules).unwrap();
        let from_json = parse_rules_text(&json).unwrap();
        assert_eq!(from_json, rules);
        let wrapped = format!("{{\"rules\":{json}}}");
        assert_eq!(parse_rules_text(&wrapped).unwrap(), rules);

        // Comments/blank lines are ignored; malformed lines report the line number.
        assert_eq!(
            parse_rules_text("# comment\n\noutbound=direct | domain_full=a.example").unwrap()[0]
                .domain_full,
            vec!["a.example"]
        );
        assert!(parse_rules_text("bogus line").unwrap_err().contains("line 1"));
        assert!(parse_rules_text("   ").is_err());
        assert_eq!(normalize_network("udp"), "udp");
        assert_eq!(normalize_network("bogus"), "");
        assert_eq!(normalize_port_token("0-80"), None);
        assert_eq!(normalize_port_token("200-100"), None);
        assert_eq!(normalize_port_token("443"), Some("443".into()));
    }
}
