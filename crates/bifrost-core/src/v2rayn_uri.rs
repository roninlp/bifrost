//! v2rayN internal URI export (`v2rayn://<configtype>/<url-safe-base64-json>`).
//!
//! Best-effort mirror of v2rayN's `InnerFmt.ToUri` / `ProfileItem` JSON (ConfigVersion 4):
//! a compact JSON object with v2rayN's PascalCase field names, nested `ProtoExtra` and
//! `TransportExtra` JSON strings, URL-safe base64 without padding. Protocols without a
//! v2rayN `EConfigType` (ShadowsocksR, Hysteria v1, Custom full configs) are skipped and
//! reported by [`export_inner_uris`]'s caller via the line count.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Map, Value, json};

use crate::model::{Profile, Protocol, TlsMode};

/// `(ConfigType number, lower-case type segment)` matching v2rayN's `EConfigType`.
pub fn config_type(p: &Profile) -> Option<(u32, &'static str)> {
    Some(match p.protocol {
        Protocol::Vmess => (1, "vmess"),
        Protocol::Shadowsocks => (3, "shadowsocks"),
        Protocol::Socks => (4, "socks"),
        Protocol::Vless => (5, "vless"),
        Protocol::Trojan => (6, "trojan"),
        Protocol::Hysteria2 => (7, "hysteria2"),
        Protocol::Tuic => (8, "tuic"),
        Protocol::WireGuard => (9, "wireguard"),
        Protocol::Http => (10, "http"),
        Protocol::AnyTls => (11, "anytls"),
        Protocol::Naive => (12, "naive"),
        Protocol::Masque => (14, "masque"),
        Protocol::ShadowsocksR | Protocol::Hysteria | Protocol::Custom => return None,
    })
}

fn insert_str(map: &mut Map<String, Value>, key: &str, value: Option<&str>) {
    if let Some(v) = value.map(str::trim).filter(|s| !s.is_empty()) {
        map.insert(key.to_string(), Value::String(v.to_string()));
    }
}

fn proto_extra(p: &Profile) -> Map<String, Value> {
    let mut m = Map::new();
    match p.protocol {
        Protocol::Vmess => {
            m.insert("AlterId".into(), json!(p.alter_id.to_string()));
            insert_str(
                &mut m,
                "VmessSecurity",
                Some(p.encryption.as_deref().unwrap_or("auto")),
            );
        }
        Protocol::Vless => {
            insert_str(&mut m, "Flow", p.flow.as_deref());
            insert_str(
                &mut m,
                "VlessEncryption",
                Some(p.encryption.as_deref().unwrap_or("none")),
            );
        }
        Protocol::Shadowsocks => {
            insert_str(&mut m, "SsMethod", p.method.as_deref());
        }
        Protocol::Hysteria2 => {
            if p.obfs
                .as_deref()
                .is_some_and(|o| o.eq_ignore_ascii_case("salamander"))
            {
                insert_str(&mut m, "SalamanderPass", p.obfs_password.as_deref());
            }
            insert_str(&mut m, "Ports", p.ports.as_deref());
            if let Some(v) = p.up_mbps {
                m.insert("UpMbps".into(), json!(v));
            }
            if let Some(v) = p.down_mbps {
                m.insert("DownMbps".into(), json!(v));
            }
        }
        Protocol::Tuic => {
            insert_str(&mut m, "CongestionControl", p.congestion_control.as_deref());
        }
        Protocol::WireGuard => {
            insert_str(&mut m, "WgPublicKey", p.peer_public_key.as_deref());
            insert_str(&mut m, "WgPresharedKey", p.preshared_key.as_deref());
            if !p.local_address.is_empty() {
                insert_str(
                    &mut m,
                    "WgInterfaceAddress",
                    Some(&p.local_address.join(",")),
                );
            }
            if !p.reserved.is_empty() {
                let reserved = p
                    .reserved
                    .iter()
                    .map(|b| b.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                insert_str(&mut m, "WgReserved", Some(&reserved));
            }
            if let Some(mtu) = p.mtu {
                m.insert("WgMtu".into(), json!(mtu));
            }
            if !p.dns.is_empty() {
                insert_str(&mut m, "WgDns", Some(&p.dns.join(",")));
            }
        }
        _ => {}
    }
    m
}

fn transport_extra(p: &Profile) -> Map<String, Value> {
    let mut m = Map::new();
    let net = p.network.trim().to_ascii_lowercase();
    insert_str(&mut m, "Host", p.host.as_deref());
    insert_str(&mut m, "RawHeaderType", p.header_type.as_deref());
    match net.as_str() {
        "grpc" => {
            insert_str(
                &mut m,
                "GrpcServiceName",
                p.service_name.as_deref().or(p.path.as_deref()),
            );
            insert_str(&mut m, "GrpcMode", p.mode.as_deref());
        }
        "xhttp" => {
            insert_str(&mut m, "Path", p.path.as_deref());
            insert_str(&mut m, "XhttpMode", p.mode.as_deref());
            insert_str(&mut m, "XhttpExtra", p.xhttp_extra.as_deref());
        }
        _ => {
            insert_str(&mut m, "Path", p.path.as_deref());
        }
    }
    m
}

fn compact_json(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

/// Build the v2rayN `ProfileItem` JSON value for one profile.
pub fn profile_item_json(p: &Profile) -> Option<Value> {
    let (config_type_num, _) = config_type(p)?;
    let mut m = Map::new();
    let index = if p.id.trim().is_empty() {
        p.compute_id()
    } else {
        p.id.clone()
    };
    m.insert("IndexId".into(), json!(index));
    m.insert("ConfigType".into(), json!(config_type_num));
    m.insert("ConfigVersion".into(), json!(4));
    insert_str(&mut m, "Remarks", Some(p.display_name()));
    insert_str(&mut m, "Address", Some(&p.address));
    m.insert("Port".into(), json!(p.port));

    // Credentials: v2rayN stores UUIDs / passwords / keys in `Password`, except TUIC where
    // Username carries the UUID and Password the secret.
    match p.protocol {
        Protocol::Vmess | Protocol::Vless => {
            insert_str(&mut m, "Password", p.uuid.as_deref());
        }
        Protocol::Trojan
        | Protocol::Hysteria2
        | Protocol::AnyTls
        | Protocol::Shadowsocks => {
            insert_str(&mut m, "Password", p.password.as_deref());
        }
        Protocol::WireGuard => {
            insert_str(&mut m, "Password", p.private_key.as_deref());
        }
        Protocol::Tuic => {
            insert_str(&mut m, "Username", p.uuid.as_deref());
            insert_str(&mut m, "Password", p.password.as_deref());
        }
        Protocol::Socks | Protocol::Http | Protocol::Naive | Protocol::Masque => {
            insert_str(&mut m, "Username", p.username.as_deref());
            insert_str(&mut m, "Password", p.password.as_deref());
        }
        _ => {}
    }

    let network = match p.network.trim().to_ascii_lowercase().as_str() {
        "" => "tcp".to_string(),
        other => other.to_string(),
    };
    insert_str(&mut m, "Network", Some(&network));
    insert_str(
        &mut m,
        "StreamSecurity",
        match p.tls {
            TlsMode::None => None,
            TlsMode::Tls => Some("tls"),
            TlsMode::Reality => Some("reality"),
        },
    );
    if p.allow_insecure {
        insert_str(&mut m, "AllowInsecure", Some("true"));
    }
    insert_str(&mut m, "Sni", p.sni.as_deref());
    if !p.alpn.is_empty() {
        insert_str(&mut m, "Alpn", Some(&p.alpn.join(",")));
    }
    insert_str(&mut m, "Fingerprint", p.fingerprint.as_deref());
    insert_str(&mut m, "PublicKey", p.public_key.as_deref());
    insert_str(&mut m, "ShortId", p.short_id.as_deref());
    insert_str(&mut m, "SpiderX", p.spider_x.as_deref());
    insert_str(&mut m, "Mldsa65Verify", p.mldsa65_verify.as_deref());
    insert_str(&mut m, "EchConfigList", p.ech_config_list.as_deref());

    let pe = proto_extra(p);
    if !pe.is_empty() {
        insert_str(&mut m, "ProtoExtra", Some(&compact_json(&Value::Object(pe))));
    }
    let te = transport_extra(p);
    if !te.is_empty() {
        insert_str(
            &mut m,
            "TransportExtra",
            Some(&compact_json(&Value::Object(te))),
        );
    }
    Some(Value::Object(m))
}

/// Build one `v2rayn://<type>/<base64url>` line for a profile that has a v2rayN config type.
pub fn inner_uri_for_profile(p: &Profile) -> Option<String> {
    let (_, type_name) = config_type(p)?;
    let item = profile_item_json(p)?;
    let encoded = URL_SAFE_NO_PAD.encode(compact_json(&item).as_bytes());
    Some(format!("v2rayn://{type_name}/{encoded}"))
}

/// Export one `v2rayn://` URI per eligible profile, one per line.
pub fn export_inner_uris<'a>(profiles: impl IntoIterator<Item = &'a Profile>) -> String {
    profiles
        .into_iter()
        .filter_map(inner_uri_for_profile)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Decode a `v2rayn://` URI back into its `ProfileItem` JSON (useful for validation/tests).
pub fn parse_inner_uri(uri: &str) -> Result<Value, String> {
    let trimmed = uri.trim();
    let rest = trimmed
        .strip_prefix("v2rayn://")
        .ok_or_else(|| "Not a v2rayn:// URI".to_string())?;
    let (_, encoded) = rest
        .split_once('/')
        .ok_or_else(|| "Missing v2rayn URI payload".to_string())?;
    let bytes = URL_SAFE_NO_PAD
        .decode(encoded.trim())
        .map_err(|e| format!("Invalid base64 payload: {e}"))?;
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("Invalid JSON payload: {e}"))?;
    if !value.is_object() {
        return Err("v2rayN URI payload must be a JSON object".to_string());
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node() -> Profile {
        Profile {
            id: "p0123456789abcdef".into(),
            remarks: "Demo VLESS".into(),
            protocol: Protocol::Vless,
            address: "node.example.net".into(),
            port: 443,
            uuid: Some("11111111-2222-3333-4444-555555555555".into()),
            network: "ws".into(),
            host: Some("cdn.example.net".into()),
            path: Some("/ws".into()),
            tls: TlsMode::Tls,
            sni: Some("cdn.example.net".into()),
            alpn: vec!["h2".into(), "http/1.1".into()],
            fingerprint: Some("chrome".into()),
            flow: Some("xtls-rprx-vision".into()),
            ..Profile::default()
        }
    }

    #[test]
    fn inner_uri_roundtrips_fields() {
        let p = node();
        let uri = inner_uri_for_profile(&p).unwrap();
        assert!(uri.starts_with("v2rayn://vless/"));
        assert!(!uri.contains('='));
        let v = parse_inner_uri(&uri).unwrap();
        assert_eq!(v["ConfigVersion"], 4);
        assert_eq!(v["ConfigType"], 5);
        assert_eq!(v["Remarks"], "Demo VLESS");
        assert_eq!(v["Address"], "node.example.net");
        assert_eq!(v["Port"], 443);
        assert_eq!(v["Password"], "11111111-2222-3333-4444-555555555555");
        assert_eq!(v["StreamSecurity"], "tls");
        assert_eq!(v["Sni"], "cdn.example.net");
        assert_eq!(v["Alpn"], "h2,http/1.1");
        assert_eq!(v["PublicKey"], Value::Null);
        let pe: Value = serde_json::from_str(v["ProtoExtra"].as_str().unwrap()).unwrap();
        assert_eq!(pe["Flow"], "xtls-rprx-vision");
        assert_eq!(pe["VlessEncryption"], "none");
        let te: Value = serde_json::from_str(v["TransportExtra"].as_str().unwrap()).unwrap();
        assert_eq!(te["Host"], "cdn.example.net");
        assert_eq!(te["Path"], "/ws");
    }

    #[test]
    fn wireguard_ss_tuic_and_skips() {
        let wg = Profile {
            protocol: Protocol::WireGuard,
            address: "wg.example.net".into(),
            port: 51820,
            private_key: Some("priv".into()),
            peer_public_key: Some("pub".into()),
            preshared_key: Some("psk".into()),
            local_address: vec!["172.16.0.2/32".into()],
            reserved: vec![1, 2, 3],
            mtu: Some(1420),
            ..Profile::default()
        };
        let uri = inner_uri_for_profile(&wg).unwrap();
        assert!(uri.starts_with("v2rayn://wireguard/"));
        let v = parse_inner_uri(&uri).unwrap();
        assert_eq!(v["ConfigType"], 9);
        let pe: Value = serde_json::from_str(v["ProtoExtra"].as_str().unwrap()).unwrap();
        assert_eq!(pe["WgPublicKey"], "pub");
        assert_eq!(pe["WgInterfaceAddress"], "172.16.0.2/32");
        assert_eq!(pe["WgReserved"], "1,2,3");
        assert_eq!(pe["WgMtu"], 1420);

        let ss = Profile {
            protocol: Protocol::Shadowsocks,
            method: Some("aes-256-gcm".into()),
            password: Some("secret".into()),
            ..wg.clone()
        };
        let v = parse_inner_uri(&inner_uri_for_profile(&ss).unwrap()).unwrap();
        assert_eq!(v["ConfigType"], 3);
        let pe: Value = serde_json::from_str(v["ProtoExtra"].as_str().unwrap()).unwrap();
        assert_eq!(pe["SsMethod"], "aes-256-gcm");

        let tuic = Profile {
            protocol: Protocol::Tuic,
            uuid: Some("uuid-value".into()),
            password: Some("pw".into()),
            congestion_control: Some("bbr".into()),
            ..wg.clone()
        };
        let v = parse_inner_uri(&inner_uri_for_profile(&tuic).unwrap()).unwrap();
        assert_eq!(v["ConfigType"], 8);
        assert_eq!(v["Username"], "uuid-value");
        assert_eq!(v["Password"], "pw");

        let mut custom = wg;
        custom.protocol = Protocol::Custom;
        assert!(inner_uri_for_profile(&custom).is_none());
        let text = export_inner_uris([&node(), &custom]);
        assert_eq!(text.lines().count(), 1);
    }
}
