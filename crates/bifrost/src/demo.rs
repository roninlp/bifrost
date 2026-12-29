//! Built-in synthetic data for `--scene demo*` renders and scripted checks.
//!
//! Everything here is fabricated: `*.example.net` / `*.example` hostnames and
//! TEST-NET IP ranges (203.0.113.0/24, 198.51.100.0/24, 192.0.2.0/24). No real
//! subscription URL, server address or credential appears in this file.

use bifrost_core::{
    ConnectionRecord, Profile, Protocol, ProxyGroup, ProxyMember, RoutingPreset, RoutingSettings,
    Settings, SubUsage, Subscription, TlsMode, preset_rules,
};

pub const DAY: i64 = 86_400;
pub const HOUR: i64 = 3_600;

/// Synthetic latency state used to seed demo scenes (mapped onto the core delay type by `State`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DemoDelay {
    Ok(u32),
    Failed(&'static str),
}

fn sub_remote(name: &str, url: &str, sort: u32, updated_ago: i64, now: i64) -> Subscription {
    Subscription {
        sort,
        updated_at: Some(now - updated_ago),
        update_interval_hours: Some(24),
        ..Subscription::remote(name, url)
    }
}

/// Subscriptions in sidebar order: three healthy remote subscriptions, one local group and one
/// remote subscription whose last update failed.
pub fn demo_subscriptions(now: i64) -> Vec<Subscription> {
    let mut subs = Vec::new();

    let mut tokyo = sub_remote(
        "Tokyo Edge",
        "https://sub.tokyo-edge.example/api/v1/client/subscribe?token=demo-tokyo-0001",
        0,
        12 * 60,
        now,
    );
    tokyo.id = "tokyo-edge".into();
    tokyo.usage = Some(SubUsage {
        upload: 18_200_000_000,
        download: 74_600_000_000,
        total: 200_000_000_000,
        expire: Some(now + 23 * DAY),
    });
    subs.push(tokyo);

    let mut frankfurt = sub_remote(
        "Frankfurt Core",
        "https://portal.fra-core.example/link/demo-fra-0042?clash=0",
        1,
        2 * HOUR + 24 * 60,
        now,
    );
    frankfurt.id = "frankfurt-core".into();
    frankfurt.update_interval_hours = Some(12);
    frankfurt.usage = Some(SubUsage {
        upload: 26_400_000_000,
        download: 148_900_000_000,
        total: 300_000_000_000,
        expire: Some(now + 8 * DAY),
    });
    subs.push(frankfurt);

    let mut pacific = sub_remote(
        "Pacific Relay",
        "https://sub.pacific-relay.example/s/demo-pac-7781",
        2,
        5 * HOUR + 10 * 60,
        now,
    );
    pacific.id = "pacific-relay".into();
    pacific.usage = Some(SubUsage {
        upload: 9_800_000_000,
        download: 36_300_000_000,
        total: 50_000_000_000,
        expire: Some(now + 2 * DAY + 5 * HOUR),
    });
    subs.push(pacific);

    let manual = Subscription {
        id: "manual".into(),
        sort: 3,
        updated_at: Some(now - 2 * DAY),
        ..Subscription::local("Manual")
    };
    subs.push(manual);

    let mut seoul = sub_remote(
        "Seoul Backup",
        "https://sub.seoul-backup.example/v2/feed/demo-kr-9034",
        4,
        3 * DAY + 4 * HOUR,
        now,
    );
    seoul.id = "seoul-backup".into();
    seoul.update_interval_hours = Some(48);
    seoul.last_error = Some(
        "HTTP 403 Forbidden — the subscription link was rejected. It may have expired or been reset by the provider."
            .into(),
    );
    subs.push(seoul);

    subs
}

#[allow(clippy::too_many_arguments)]
fn node(
    sub: &Subscription,
    remarks: &str,
    protocol: Protocol,
    address: &str,
    port: u16,
    network: &str,
    tls: TlsMode,
    now: i64,
    f: impl FnOnce(&mut Profile),
) -> Profile {
    let mut p = Profile {
        sub_id: Some(sub.id.clone()),
        remarks: remarks.into(),
        protocol,
        address: address.into(),
        port,
        network: network.into(),
        tls,
        added_at: now - 3 * DAY,
        ..Profile::default()
    };
    f(&mut p);
    p.with_id()
}

/// The 18 demo connections distributed over the demo subscriptions.
pub fn demo_profiles(subs: &[Subscription], now: i64) -> Vec<Profile> {
    let (tokyo, frankfurt, pacific, manual) = (&subs[0], &subs[1], &subs[2], &subs[3]);
    let mut out = Vec::new();

    // ---- Tokyo Edge (5) -------------------------------------------------
    out.push(node(
        tokyo,
        "Tokyo · NTT Edge 01",
        Protocol::Vless,
        "jp-01.tokyo-edge.example",
        443,
        "tcp",
        TlsMode::Reality,
        now,
        |p| {
            p.uuid = Some("00000000-0000-4000-8000-00000000a001".into());
            p.flow = Some("xtls-rprx-vision".into());
            p.sni = Some("edge.tokyo.example.net".into());
            p.fingerprint = Some("chrome".into());
            p.public_key = Some("AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA".into());
            p.short_id = Some("6a1f0c2d".into());
        },
    ));
    out.push(node(
        tokyo,
        "Tokyo · SoftBank WS 02",
        Protocol::Vless,
        "jp-02.tokyo-edge.example",
        443,
        "ws",
        TlsMode::Tls,
        now,
        |p| {
            p.uuid = Some("00000000-0000-4000-8000-00000000a002".into());
            p.host = Some("ws.tokyo-edge.example".into());
            p.path = Some("/ray".into());
            p.sni = Some("ws.tokyo-edge.example".into());
            p.fingerprint = Some("chrome".into());
            p.alpn = vec!["h2".into(), "http/1.1".into()];
        },
    ));
    out.push(node(
        tokyo,
        "Osaka · IIJ Relay 01",
        Protocol::Vmess,
        "osaka-01.tokyo-edge.example",
        8443,
        "ws",
        TlsMode::Tls,
        now,
        |p| {
            p.uuid = Some("00000000-0000-4000-8000-00000000a003".into());
            p.encryption = Some("auto".into());
            p.host = Some("cdn.tokyo-edge.example".into());
            p.path = Some("/v2/stream".into());
            p.sni = Some("cdn.tokyo-edge.example".into());
        },
    ));
    out.push(node(
        tokyo,
        "Tokyo · XHTTP Reality 03",
        Protocol::Vless,
        "jp-03.tokyo-edge.example",
        443,
        "xhttp",
        TlsMode::Reality,
        now,
        |p| {
            p.uuid = Some("00000000-0000-4000-8000-00000000a004".into());
            p.flow = Some("xtls-rprx-vision".into());
            p.path = Some("/xhttp".into());
            p.mode = Some("auto".into());
            p.sni = Some("www.example.net".into());
            p.fingerprint = Some("firefox".into());
            p.public_key = Some("AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA".into());
            p.short_id = Some("89be0f11".into());
        },
    ));
    out.push(node(
        tokyo,
        "Nagoya · Hysteria2",
        Protocol::Hysteria2,
        "ngy-01.tokyo-edge.example",
        8443,
        "udp",
        TlsMode::Tls,
        now,
        |p| {
            p.password = Some("demo-password-nagoya".into());
            p.sni = Some("ngy-01.tokyo-edge.example".into());
            p.obfs = Some("salamander".into());
            p.obfs_password = Some("demo-obfs-secret".into());
            p.alpn = vec!["h3".into()];
        },
    ));

    // ---- Frankfurt Core (5) --------------------------------------------
    out.push(node(
        frankfurt,
        "Frankfurt · DE-CIX 01",
        Protocol::Trojan,
        "fra-01.fra-core.example",
        443,
        "tcp",
        TlsMode::Tls,
        now,
        |p| {
            p.password = Some("demo-password-frankfurt".into());
            p.sni = Some("fra-01.fra-core.example".into());
            p.alpn = vec!["h2".into(), "http/1.1".into()];
            p.fingerprint = Some("chrome".into());
        },
    ));
    out.push(node(
        frankfurt,
        "Amsterdam · AMS-IX 02",
        Protocol::Vless,
        "ams-02.fra-core.example",
        443,
        "grpc",
        TlsMode::Tls,
        now,
        |p| {
            p.uuid = Some("00000000-0000-4000-8000-00000000b002".into());
            p.service_name = Some("grpc-tunnel".into());
            p.mode = Some("gun".into());
            p.sni = Some("ams-02.fra-core.example".into());
            p.alpn = vec!["h2".into()];
        },
    ));
    out.push(node(
        frankfurt,
        "Frankfurt · WireGuard 01",
        Protocol::WireGuard,
        "wg-01.fra-core.example",
        51820,
        "udp",
        TlsMode::None,
        now,
        |p| {
            p.private_key = Some("CgsMDQ4PEBESExQVFhcYGRobHB0eHyAhIiMkJSYnKCk".into());
            p.peer_public_key = Some("MjM0NTY3ODk6Ozw9Pj9AQUJDREVGR0hJSktMTU5PUFE".into());
            p.local_address = vec!["172.16.0.2/32".into(), "fd00::2/128".into()];
            p.mtu = Some(1420);
        },
    ));
    out.push(node(
        frankfurt,
        "Zurich · Shadowsocks 01",
        Protocol::Shadowsocks,
        "zrh-01.fra-core.example",
        8388,
        "tcp",
        TlsMode::None,
        now,
        |p| {
            p.method = Some("2022-blake3-aes-128-gcm".into());
            p.password = Some("demo-ss-password-placeholder".into());
        },
    ));
    out.push(node(
        frankfurt,
        "Paris · TUIC 01",
        Protocol::Tuic,
        "cdg-01.fra-core.example",
        8443,
        "udp",
        TlsMode::Tls,
        now,
        |p| {
            p.uuid = Some("00000000-0000-4000-8000-00000000b005".into());
            p.password = Some("demo-tuic-password".into());
            p.congestion_control = Some("bbr".into());
            p.udp_relay_mode = Some("native".into());
            p.sni = Some("cdg-01.fra-core.example".into());
            p.alpn = vec!["h3".into()];
        },
    ));

    // ---- Pacific Relay (4) ---------------------------------------------
    out.push(node(
        pacific,
        "Singapore · SG 01",
        Protocol::Vless,
        "sg-01.pacific-relay.example",
        443,
        "ws",
        TlsMode::Tls,
        now,
        |p| {
            p.uuid = Some("00000000-0000-4000-8000-00000000c001".into());
            p.host = Some("sg-01.pacific-relay.example".into());
            p.path = Some("/sg".into());
            p.sni = Some("sg-01.pacific-relay.example".into());
        },
    ));
    out.push(node(
        pacific,
        "Los Angeles · LAX 01",
        Protocol::Vmess,
        "lax-01.pacific-relay.example",
        443,
        "ws",
        TlsMode::Tls,
        now,
        |p| {
            p.uuid = Some("00000000-0000-4000-8000-00000000c002".into());
            p.encryption = Some("auto".into());
            p.host = Some("lax-01.pacific-relay.example".into());
            p.path = Some("/lax".into());
            p.sni = Some("lax-01.pacific-relay.example".into());
        },
    ));
    out.push(node(
        pacific,
        "Sydney · SYD 01",
        Protocol::Trojan,
        "syd-01.pacific-relay.example",
        443,
        "tcp",
        TlsMode::Tls,
        now,
        |p| {
            p.password = Some("demo-password-sydney".into());
            p.sni = Some("syd-01.pacific-relay.example".into());
        },
    ));
    out.push(node(
        pacific,
        "Seattle · AnyTLS 01",
        Protocol::AnyTls,
        "sea-01.pacific-relay.example",
        443,
        "tcp",
        TlsMode::Tls,
        now,
        |p| {
            p.password = Some("demo-password-seattle".into());
            p.sni = Some("sea-01.pacific-relay.example".into());
            p.alpn = vec!["h2".into(), "http/1.1".into()];
            p.fingerprint = Some("chrome".into());
        },
    ));

    // ---- Manual (4) -----------------------------------------------------
    out.push(node(
        manual,
        "Self-hosted · Tokyo VPS",
        Protocol::Vless,
        "203.0.113.24",
        443,
        "tcp",
        TlsMode::Reality,
        now,
        |p| {
            p.uuid = Some("00000000-0000-4000-8000-00000000d001".into());
            p.flow = Some("xtls-rprx-vision".into());
            p.sni = Some("www.example.org".into());
            p.fingerprint = Some("chrome".into());
            p.public_key = Some("AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA".into());
            p.short_id = Some("3c9e12aa".into());
        },
    ));
    out.push(node(
        manual,
        "Self-hosted · Frankfurt VPS",
        Protocol::Trojan,
        "198.51.100.42",
        443,
        "tcp",
        TlsMode::Tls,
        now,
        |p| {
            p.password = Some("demo-password-selfhost".into());
            p.sni = Some("de.example.org".into());
            p.alpn = vec!["h2".into(), "http/1.1".into()];
        },
    ));
    out.push(node(
        manual,
        "SOCKS5 · Home Lab",
        Protocol::Socks,
        "192.0.2.10",
        1080,
        "tcp",
        TlsMode::None,
        now,
        |p| {
            p.username = Some("demo".into());
            p.password = Some("demo".into());
        },
    ));
    out.push(node(
        manual,
        "HTTP Proxy · Office",
        Protocol::Http,
        "proxy.office.example",
        8443,
        "tcp",
        TlsMode::Tls,
        now,
        |p| {
            p.username = Some("demo".into());
            p.password = Some("demo".into());
            p.sni = Some("proxy.office.example".into());
        },
    ));

    out
}

/// Synthetic latency results for the 18 demo connections (by index into `demo_profiles`).
/// `None` means "not tested yet" (rendered as a faint dash).
pub fn demo_delays(profiles: &[Profile]) -> Vec<(String, DemoDelay)> {
    // Index -> delay. 13 (Sydney) times out; 9 (Paris TUIC) stays untested.
    let table: [Option<DemoDelay>; 18] = [
        Some(DemoDelay::Ok(42)),
        Some(DemoDelay::Ok(68)),
        Some(DemoDelay::Ok(96)),
        Some(DemoDelay::Ok(134)),
        Some(DemoDelay::Ok(118)),
        Some(DemoDelay::Ok(212)),
        Some(DemoDelay::Ok(248)),
        Some(DemoDelay::Ok(196)),
        Some(DemoDelay::Ok(224)),
        None,
        Some(DemoDelay::Ok(268)),
        Some(DemoDelay::Ok(176)),
        Some(DemoDelay::Failed("connection timed out")),
        Some(DemoDelay::Ok(289)),
        Some(DemoDelay::Ok(58)),
        Some(DemoDelay::Ok(201)),
        Some(DemoDelay::Ok(12)),
        Some(DemoDelay::Ok(34)),
    ];
    profiles
        .iter()
        .zip(table)
        .filter_map(|(p, d)| d.map(|d| (p.id.clone(), d)))
        .collect()
}

/// Connection ids of the "Seoul Backup" group that a successful refresh adds in demo mode.
pub fn recovered_profiles(sub: &Subscription, now: i64) -> Vec<Profile> {
    vec![
        node(
            sub,
            "Seoul · KT Cloud 01",
            Protocol::Vless,
            "sel-01.seoul-backup.example",
            443,
            "ws",
            TlsMode::Tls,
            now,
            |p| {
                p.uuid = Some("00000000-0000-4000-8000-00000000e001".into());
                p.host = Some("sel-01.seoul-backup.example".into());
                p.path = Some("/kr".into());
                p.sni = Some("sel-01.seoul-backup.example".into());
            },
        ),
        node(
            sub,
            "Busan · LG U+ 02",
            Protocol::Trojan,
            "pus-02.seoul-backup.example",
            443,
            "tcp",
            TlsMode::Tls,
            now,
            |p| {
                p.password = Some("demo-password-busan".into());
                p.sni = Some("pus-02.seoul-backup.example".into());
            },
        ),
    ]
}

/// Three plausible connections that a demo "Add subscription" synthesises.
pub fn synthetic_profiles(sub: &Subscription, now: i64) -> Vec<Profile> {
    let host = crate::theme::url_host(&sub.url);
    let host = if host == "—" {
        "new-node.example".to_owned()
    } else {
        host
    };
    let mut out = Vec::new();
    // Strip a leading "sub." so generated hostnames stay plausible.
    let base = host.trim_start_matches("sub.").trim_start_matches("www.");
    out.push(node(
        sub,
        "Singapore · Edge 01",
        Protocol::Vless,
        &format!("sg-01.{base}"),
        443,
        "tcp",
        TlsMode::Reality,
        now,
        |p| {
            p.uuid = Some("00000000-0000-4000-8000-0000000000a1".into());
            p.flow = Some("xtls-rprx-vision".into());
            p.sni = Some("www.example.net".into());
            p.fingerprint = Some("chrome".into());
            p.public_key = Some("AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA".into());
            p.short_id = Some("41c0ffee".into());
        },
    ));
    out.push(node(
        sub,
        "Tokyo · Edge 02",
        Protocol::Vmess,
        &format!("jp-02.{base}"),
        443,
        "ws",
        TlsMode::Tls,
        now,
        |p| {
            p.uuid = Some("00000000-0000-4000-8000-0000000000a2".into());
            p.encryption = Some("auto".into());
            p.host = Some(format!("jp-02.{base}"));
            p.path = Some("/ws".into());
            p.sni = Some(format!("jp-02.{base}"));
        },
    ));
    out.push(node(
        sub,
        "Frankfurt · Edge 03",
        Protocol::Trojan,
        &format!("de-03.{base}"),
        443,
        "tcp",
        TlsMode::Tls,
        now,
        |p| {
            p.password = Some("demo-password-added".into());
            p.sni = Some(format!("de-03.{base}"));
            p.alpn = vec!["h2".into(), "http/1.1".into()];
        },
    ));
    out
}

/// Demo settings: defaults plus a plausible regional routing preset.
pub fn demo_settings() -> Settings {
    let mut s = Settings::default();
    let mut routing = RoutingSettings::default();
    routing.rules = preset_rules(RoutingPreset::China);
    routing.preset = RoutingPreset::China.tag().to_string();
    routing.geo_update_interval_hours = 24;
    routing.last_geo_update = Some(1_800_000_000 - 2 * DAY);
    s.routing = routing;
    s.stats_enabled = true;
    s.keep_older_on_dedupe = true;
    s
}

/// Core binaries reported as available in demo scenes.
pub fn demo_cores() -> bifrost_core::CoreAvailability {
    bifrost_core::CoreAvailability {
        sing_box: Some(std::path::PathBuf::from("/usr/local/bin/sing-box")),
        xray: Some(std::path::PathBuf::from("/usr/local/bin/xray")),
    }
}

/// Synthetic application log lines for the log viewer demo.
pub fn demo_logs() -> Vec<String> {
    vec![
        "[09:58:02] App started · configuration loaded".to_string(),
        "[09:58:03] Proxy cores detected: sing-box, Xray".to_string(),
        "[09:58:14] Connected to Tokyo · NTT Edge 01 via sing-box".to_string(),
        "[09:58:14] Local mixed proxy listening on 127.0.0.1:20808".to_string(),
        "[09:59:01] Clash API refresh: 7 active connections".to_string(),
        "[09:59:31] Latency test finished · 17 tested, 16 reachable".to_string(),
        "[10:00:02] Subscription “Tokyo Edge” refreshed · 5 connections".to_string(),
        "[10:00:44] Warning: subscription “Seoul Backup” returned HTTP 403".to_string(),
        "[10:01:09] Error: transient test core timed out for Sydney · SYD 01".to_string(),
        "[10:01:20] Switched proxy selector to Tokyo · SoftBank WS 02".to_string(),
        "[10:02:05] Geo sources up to date (geoip.dat, geosite.dat)".to_string(),
    ]
}

/// Synthetic sing-box style core log tail for the log viewer demo (no real addresses).
pub fn demo_core_log() -> String {
    [
        "2026-01-01 10:00:01 INFO[0000] sing-box started (version 1.13.19)",
        "2026-01-01 10:00:01 INFO[0000] inbound/mixed[socks]: tcp server started at 127.0.0.1:20808",
        "2026-01-01 10:00:01 INFO[0000] experimental/clash_api: restapi: listening at 127.0.0.1:20809",
        "2026-01-01 10:00:05 INFO[0004] inbound connection to www.example.net:443",
        "2026-01-01 10:00:05 DEBUG[0004] outbound/vless[jp-01]: connected to jp-01.tokyo-edge.example:443",
        "2026-01-01 10:00:06 INFO[0005] inbound connection to api.service.example:443",
        "2026-01-01 10:00:09 WARN[0008] outbound connection to slow.example.net:443: handshake timeout",
        "2026-01-01 10:00:12 INFO[0011] inbound connection to cdn.assets.example:443",
        "2026-01-01 10:00:19 ERROR[0018] dns: exchange failed for blocked.example: context deadline exceeded",
    ]
    .join("\n")
}

/// Synthetic active Clash API connections for the demo.
pub fn demo_clash_connections(profiles: &[Profile], now: i64) -> Vec<ConnectionRecord> {
    let tags: Vec<String> = profiles.iter().take(4).map(|p| p.id.clone()).collect();
    let tag = |i: usize| {
        if tags.is_empty() {
            return String::new();
        }
        tags[i % tags.len()].clone()
    };
    let rows: [(&str, &str, u16, &str, &str, &str, u64, u64); 7] = [
        ("www.example.net", "203.0.113.10", 443, "tcp", "DomainSuffix", "example.net", 184_320, 2_412_800),
        ("api.service.example", "203.0.113.24", 443, "tcp", "DomainKeyword", "service", 96_512, 884_224),
        ("cdn.assets.example", "198.51.100.7", 443, "tcp", "RuleSet", "geosite-example", 42_112, 6_920_100),
        ("push.edge.example", "198.51.100.19", 443, "tcp", "DomainSuffix", "edge.example", 12_800, 64_300),
        ("ntp.pool.example", "192.0.2.123", 123, "udp", "IPCIDR", "192.0.2.0/24", 2_048, 2_048),
        ("update.vendor.example", "203.0.113.88", 443, "tcp", "ProcessName", "updater", 8_192, 128_400),
        ("metrics.internal.example", "192.0.2.40", 8443, "tcp", "Final", "proxy", 21_504, 310_720),
    ];
    rows.iter()
        .enumerate()
        .map(|(i, (host, ip, port, network, rule, payload, up, down))| ConnectionRecord {
            id: format!("demo-conn-{}", i + 1),
            chains: vec!["proxy".into(), tag(i)],
            upload: *up,
            download: *down,
            host: (*host).into(),
            destination_ip: (*ip).into(),
            destination_port: *port,
            network: (*network).into(),
            rule: (*rule).into(),
            rule_payload: (*payload).into(),
            start: format!("{}Z", now - 30 - i as i64 * 45),
            process: if i == 5 { "updater".into() } else { "demo-app".into() },
        })
        .collect()
}

/// Synthetic Clash API proxy groups for the demo.
pub fn demo_proxy_groups(profiles: &[Profile]) -> Vec<ProxyGroup> {
    let delays = demo_delays(profiles);
    let delay_of = |id: &str| {
        delays.iter().find_map(|(pid, d)| match d {
            DemoDelay::Ok(ms) if pid == id => Some(*ms),
            _ => None,
        })
    };
    let all: Vec<String> = profiles.iter().map(|p| p.id.clone()).collect();
    let make_member = |p: &Profile, now: bool| ProxyMember {
        name: p.id.clone(),
        kind: p.protocol.tag().to_string(),
        now,
        alive: Some(delay_of(&p.id).is_some()),
        delay_ms: delay_of(&p.id),
    };
    let proxy = ProxyGroup {
        name: "proxy".into(),
        kind: "Selector".into(),
        now: profiles.first().map(|p| p.id.clone()).unwrap_or_default(),
        all: all.clone(),
        members: profiles
            .iter()
            .enumerate()
            .map(|(i, p)| make_member(p, i == 0))
            .collect(),
    };
    let auto_members: Vec<&Profile> = profiles.iter().take(5).collect();
    let auto_now = auto_members
        .iter()
        .min_by_key(|p| delay_of(&p.id).unwrap_or(u32::MAX))
        .map(|p| p.id.clone())
        .unwrap_or_default();
    let auto = ProxyGroup {
        name: "Auto · url-test".into(),
        kind: "URLTest".into(),
        now: auto_now.clone(),
        all: auto_members.iter().map(|p| p.id.clone()).collect(),
        members: auto_members
            .iter()
            .map(|p| make_member(p, p.id == auto_now))
            .collect(),
    };
    vec![proxy, auto]
}

#[cfg(test)]
mod tests {
    use super::*;
    use bifrost_core::{is_connectable, parse_links};

    #[test]
    fn demo_dataset_is_consistent_and_connectable() {
        let now = 1_800_000_000;
        let subs = demo_subscriptions(now);
        assert_eq!(subs.len(), 5);
        assert_eq!(subs[0].id, "tokyo-edge");
        let profiles = demo_profiles(&subs, now);
        assert_eq!(profiles.len(), 18);
        for p in &profiles {
            assert!(
                is_connectable(p),
                "demo profile not connectable: {} ({:?})",
                p.remarks,
                p.protocol
            );
            assert!(!p.id.is_empty());
        }
        let delays = demo_delays(&profiles);
        assert_eq!(delays.len(), 17);
        // The failed subscription recovers with connectable nodes; new subscriptions stay valid.
        let recovered = recovered_profiles(&subs[4], now);
        assert!(!recovered.is_empty());
        for p in &recovered {
            assert!(
                is_connectable(p),
                "recovered profile not connectable: {}",
                p.remarks
            );
        }
        let synthetic = synthetic_profiles(&subs[1], now);
        for p in &synthetic {
            assert!(
                is_connectable(p),
                "synthetic profile not connectable: {}",
                p.remarks
            );
        }
        let sample = parse_links(crate::scenes::IMPORT_SAMPLE);
        let valid = sample.into_iter().filter(|r| r.is_ok()).count();
        assert_eq!(valid, 3, "all three sample import links should parse");
        for parsed in parse_links(crate::scenes::IMPORT_SAMPLE)
            .into_iter()
            .flatten()
        {
            assert!(
                is_connectable(&parsed),
                "parsed import link not connectable: {}",
                parsed.remarks
            );
        }
    }
}
