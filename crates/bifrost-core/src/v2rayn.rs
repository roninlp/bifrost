//! Read-only import of v2rayN's `guiNDB.db` (7.25 schema).
//!
//! The database is opened with `SQLITE_OPEN_READ_ONLY`; nothing here ever
//! writes to v2rayN's directory. All ids are deterministic Bifrost ids derived
//! from canonical connection fields / URLs.

use crate::link::{
    normalize_cidr, normalize_header_type, normalize_network, parse_reserved, pct_decode,
    split_alpn,
};
use crate::model::{
    PersistedState, Profile, Protocol, SubKind, Subscription, TlsMode, now_unix, stable_id,
};
use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum V2rayNError {
    #[error("v2rayN database not found: {0}")]
    NotFound(PathBuf),
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid v2rayN database: {0}")]
    Invalid(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportSummary {
    pub subscriptions_added: usize,
    pub subscriptions_updated: usize,
    pub profiles_added: usize,
    /// Includes duplicate profiles and invalid rows.
    pub profiles_skipped: usize,
    /// Invalid placeholder rows (port 0, empty address, missing credentials,
    /// unsupported ConfigType, ...).
    pub invalid_rows_skipped: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportResult {
    pub subscriptions: Vec<Subscription>,
    pub profiles: Vec<Profile>,
    pub summary: ImportSummary,
}

/// Locate v2rayN's `guiNDB.db` in the usual per-platform locations.
pub fn v2rayn_default_path() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(explicit) = std::env::var_os("BIFROST_V2RAYN_DB")
        && !explicit.is_empty()
    {
        candidates.push(PathBuf::from(explicit));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if let Some(home) = &home {
        candidates.push(home.join(".local/share/v2rayN/guiConfigs/guiNDB.db"));
        candidates.push(home.join(".config/v2rayN/guiConfigs/guiNDB.db"));
        candidates.push(home.join("Library/Application Support/v2rayN/guiConfigs/guiNDB.db"));
    }
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
        candidates.push(PathBuf::from(xdg).join("v2rayN/guiConfigs/guiNDB.db"));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        candidates.push(PathBuf::from(xdg).join("v2rayN/guiConfigs/guiNDB.db"));
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        candidates.push(PathBuf::from(appdata).join("v2rayN/guiConfigs/guiNDB.db"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local).join("v2rayN/guiConfigs/guiNDB.db"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

struct RawSubscription {
    vn_id: String,
    sub: Subscription,
}

struct RawProfile {
    vn_subid: String,
    profile: Profile,
}

struct RawDb {
    subs: Vec<RawSubscription>,
    profiles: Vec<RawProfile>,
    invalid_rows: usize,
}

fn open_readonly(db_path: &Path) -> Result<Connection, V2rayNError> {
    if !db_path.is_file() {
        return Err(V2rayNError::NotFound(db_path.to_path_buf()));
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Ok(Connection::open_with_flags(db_path, flags)?)
}

fn column_index(stmt: &rusqlite::Statement<'_>) -> HashMap<String, usize> {
    stmt.column_names()
        .enumerate()
        .map(|(i, name)| (name.to_ascii_lowercase(), i))
        .collect()
}

fn col_value(row: &Row<'_>, cols: &HashMap<String, usize>, name: &str) -> Option<Value> {
    let idx = *cols.get(&name.to_ascii_lowercase())?;
    row.get::<_, Value>(idx).ok()
}

fn col_string(row: &Row<'_>, cols: &HashMap<String, usize>, name: &str) -> Option<String> {
    match col_value(row, cols, name)? {
        Value::Null => None,
        Value::Text(s) => Some(s),
        Value::Integer(i) => Some(i.to_string()),
        Value::Real(f) => Some(f.to_string()),
        Value::Blob(b) => Some(String::from_utf8_lossy(&b).into_owned()),
    }
}

fn col_trimmed(row: &Row<'_>, cols: &HashMap<String, usize>, name: &str) -> Option<String> {
    col_string(row, cols, name)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn col_i64(row: &Row<'_>, cols: &HashMap<String, usize>, name: &str) -> Option<i64> {
    match col_value(row, cols, name)? {
        Value::Integer(i) => Some(i),
        Value::Real(f) => Some(f as i64),
        Value::Text(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn parse_json_obj(raw: &str) -> Option<JsonValue> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    serde_json::from_str::<JsonValue>(trimmed)
        .ok()
        .filter(|v| v.is_object())
}

fn obj_get<'a>(obj: &'a Option<JsonValue>, keys: &[&str]) -> Option<&'a JsonValue> {
    let map = obj.as_ref()?.as_object()?;
    for key in keys {
        if let Some(v) = map.get(*key)
            && !v.is_null()
        {
            return Some(v);
        }
    }
    for (k, v) in map {
        if keys.iter().any(|want| k.eq_ignore_ascii_case(want)) && !v.is_null() {
            return Some(v);
        }
    }
    None
}

fn jstr(obj: &Option<JsonValue>, keys: &[&str]) -> Option<String> {
    match obj_get(obj, keys)? {
        JsonValue::String(s) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        }
        JsonValue::Number(n) => Some(n.to_string()),
        JsonValue::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn j_u16(obj: &Option<JsonValue>, keys: &[&str]) -> Option<u16> {
    match obj_get(obj, keys)? {
        JsonValue::Number(n) => n
            .as_u64()
            .and_then(|v| u16::try_from(v).ok())
            .or_else(|| n.as_i64().and_then(|v| u16::try_from(v).ok())),
        JsonValue::String(s) => s.trim().parse::<u16>().ok(),
        _ => None,
    }
}

fn bool_text(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes" | "on"
    )
}

fn read_raw(db_path: &Path) -> Result<RawDb, V2rayNError> {
    let conn = open_readonly(db_path)?;
    let mut subs = Vec::new();
    {
        let mut stmt = conn.prepare("SELECT * FROM SubItem")?;
        let cols = column_index(&stmt);
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let vn_id = col_trimmed(row, &cols, "Id").unwrap_or_default();
            let url = col_trimmed(row, &cols, "Url").unwrap_or_default();
            let kind = if url.is_empty() {
                SubKind::Local
            } else {
                SubKind::Remote
            };
            let remark = col_trimmed(row, &cols, "Remarks");
            let name = remark.unwrap_or_else(|| {
                if kind == SubKind::Remote {
                    url::Url::parse(&url)
                        .ok()
                        .and_then(|u| u.host_str().map(|h| h.to_string()))
                        .unwrap_or_else(|| "Subscription".to_string())
                } else {
                    "Local Group".to_string()
                }
            });
            let enabled = col_i64(row, &cols, "Enabled")
                .map(|v| v != 0)
                .unwrap_or(true);
            let sort_raw = col_i64(row, &cols, "Sort").unwrap_or(0);
            let sort = sort_raw.clamp(0, u32::MAX as i64) as u32;
            let updated_at = col_i64(row, &cols, "UpdateTime").filter(|v| *v > 0);
            let id = match kind {
                SubKind::Remote => stable_id("s", &url),
                SubKind::Local => stable_id("s", &format!("local:{name}:{vn_id}")),
            };
            subs.push(RawSubscription {
                vn_id,
                sub: Subscription {
                    id,
                    name,
                    url,
                    kind,
                    enabled,
                    updated_at,
                    update_interval_hours: None,
                    usage: None,
                    last_error: None,
                    sort,
                    ..Subscription::default()
                },
            });
        }
    }

    let mut profiles = Vec::new();
    let mut invalid_rows = 0usize;
    {
        let mut stmt = conn.prepare("SELECT * FROM ProfileItem")?;
        let cols = column_index(&stmt);
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            match map_profile_row(row, &cols) {
                Ok(profile) => profiles.push(profile),
                Err(_) => invalid_rows += 1,
            }
        }
    }
    Ok(RawDb {
        subs,
        profiles,
        invalid_rows,
    })
}

fn map_custom_row(
    row: &Row<'_>,
    cols: &HashMap<String, usize>,
) -> Result<RawProfile, String> {
    let pe = col_string(row, cols, "ProtoExtra").and_then(|s| parse_json_obj(&s));
    let raw = col_string(row, cols, "Config")
        .or_else(|| col_string(row, cols, "ConfigText"))
        .or_else(|| col_string(row, cols, "CustomConfig"))
        .or_else(|| col_string(row, cols, "Extra"))
        .or_else(|| jstr(&pe, &["Config", "CustomConfig", "RawConfig", "FullConfig"]))
        .or_else(|| {
            col_string(row, cols, "Address")
                .filter(|s| s.trim_start().starts_with('{'))
        })
        .ok_or("missing custom config JSON")?;
    let core_hint = if let Some(pe) = &pe {
        jstr(&Some(pe.clone()), &["CoreType", "Core", "CoreName"]).map(|s| {
            if let Ok(n) = s.trim().parse::<i64>() {
                match n {
                    1 => crate::model::CoreChoice::SingBox,
                    2 => crate::model::CoreChoice::Xray,
                    _ => crate::model::CoreChoice::Auto,
                }
            } else {
                crate::model::CoreChoice::from_tag(&s)
            }
        })
    } else {
        None
    }
    .or_else(|| {
        col_i64(row, cols, "CoreType").map(|n| match n {
            1 => crate::model::CoreChoice::SingBox,
            2 => crate::model::CoreChoice::Xray,
            _ => crate::model::CoreChoice::Auto,
        })
    });
    let remarks = col_trimmed(row, cols, "Remarks").unwrap_or_else(|| "Custom config".to_string());
    let mut profile = crate::config::profile_from_custom_config(&raw, &remarks, core_hint)
        .map_err(|e| e.to_string())?;
    profile.detour = col_trimmed(row, cols, "PrevProfile")
        .or_else(|| col_trimmed(row, cols, "PrevProxy"))
        .or_else(|| jstr(&pe, &["PrevProxy", "PrevProfile"]));
    profile.next_proxy = col_trimmed(row, cols, "NextProfile")
        .or_else(|| col_trimmed(row, cols, "NextProxy"))
        .or_else(|| jstr(&pe, &["NextProxy", "NextProfile"]));
    profile.assign_id();
    Ok(RawProfile {
        vn_subid: col_trimmed(row, cols, "Subid").unwrap_or_default(),
        profile,
    })
}

fn map_profile_row(row: &Row<'_>, cols: &HashMap<String, usize>) -> Result<RawProfile, String> {
    let config_type = col_i64(row, cols, "ConfigType").ok_or("missing ConfigType")?;
    if config_type == 2 {
        return map_custom_row(row, cols);
    }
    let protocol = match config_type {
        1 => Protocol::Vmess,
        3 => Protocol::Shadowsocks,
        4 => Protocol::Socks,
        5 => Protocol::Vless,
        6 => Protocol::Trojan,
        7 => Protocol::Hysteria2,
        8 => Protocol::Tuic,
        9 => Protocol::WireGuard,
        10 => Protocol::Http,
        11 => Protocol::AnyTls,
        12 => Protocol::Naive,
        13 => Protocol::Masque,
        _ => return Err(format!("unsupported ConfigType {config_type}")),
    };
    let address_raw = col_trimmed(row, cols, "Address").ok_or("missing Address")?;
    let address = address_raw
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(&address_raw)
        .to_string();
    let port_i = col_i64(row, cols, "Port").ok_or("missing Port")?;
    if !(1..=65535).contains(&port_i) {
        return Err(format!("invalid Port {port_i}"));
    }
    let port = port_i as u16;
    let vn_subid = col_trimmed(row, cols, "Subid").unwrap_or_default();
    let remarks = col_trimmed(row, cols, "Remarks").unwrap_or_else(|| format!("{address}:{port}"));

    let password_col = col_string(row, cols, "Password").filter(|s| !s.trim().is_empty());
    let uuid_col = |row: &Row<'_>, cols: &HashMap<String, usize>| -> Option<String> {
        password_col
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| col_trimmed(row, cols, "Id"))
    };
    let username = col_string(row, cols, "Username")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let network_col = col_trimmed(row, cols, "Network")
        .map(|n| normalize_network(&n))
        .unwrap_or_else(|| "tcp".to_string());
    let stream_security = col_trimmed(row, cols, "StreamSecurity").map(|s| s.to_ascii_lowercase());
    let tls_mode = match stream_security.as_deref() {
        Some("tls") => TlsMode::Tls,
        Some("reality") => TlsMode::Reality,
        _ => TlsMode::None,
    };
    let allow_insecure = col_string(row, cols, "AllowInsecure")
        .map(|s| bool_text(&s))
        .unwrap_or(false);
    let sni = col_trimmed(row, cols, "Sni")
        .map(|s| pct_decode(&s))
        .filter(|s| !s.is_empty());
    let alpn: Vec<String> = col_string(row, cols, "Alpn")
        .map(|s| split_alpn(&pct_decode(&s)))
        .unwrap_or_default();
    let fingerprint = col_trimmed(row, cols, "Fingerprint");
    let public_key = col_trimmed(row, cols, "PublicKey");
    let short_id = col_trimmed(row, cols, "ShortId");
    let spider_x = col_trimmed(row, cols, "SpiderX")
        .map(|s| pct_decode(&s))
        .filter(|s| !s.is_empty());
    let mldsa65_verify = col_trimmed(row, cols, "Mldsa65Verify");
    let ech_config_list = col_trimmed(row, cols, "EchConfigList");

    let pe = col_string(row, cols, "ProtoExtra").and_then(|s| parse_json_obj(&s));
    let te = col_string(row, cols, "TransportExtra").and_then(|s| parse_json_obj(&s));

    let te_host = jstr(&te, &["Host"])
        .map(|s| pct_decode(s.trim()))
        .filter(|s| !s.is_empty());
    let te_path = jstr(&te, &["Path"])
        .map(|s| pct_decode(s.trim()))
        .filter(|s| !s.is_empty());
    let te_header = jstr(&te, &["RawHeaderType"]).and_then(|s| normalize_header_type(&s));
    let xhttp_mode = jstr(&te, &["XhttpMode"])
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let xhttp_extra = jstr(&te, &["XhttpExtra"]).and_then(|raw| {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let decoded = if trimmed.contains('%') {
            pct_decode(trimmed)
        } else {
            trimmed.to_string()
        };
        let decoded = decoded.trim().to_string();
        if decoded.is_empty() {
            return None;
        }
        match serde_json::from_str::<JsonValue>(&decoded) {
            Ok(v) if v.is_object() => Some(decoded),
            _ => None,
        }
    });
    let grpc_service = jstr(&te, &["GrpcServiceName"])
        .map(|s| pct_decode(s.trim()))
        .filter(|s| !s.is_empty());
    let grpc_authority = jstr(&te, &["GrpcAuthority"])
        .map(|s| pct_decode(s.trim()))
        .filter(|s| !s.is_empty());
    let grpc_mode = jstr(&te, &["GrpcMode"])
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let mut p = Profile {
        protocol,
        address,
        port,
        remarks,
        sub_id: None,
        raw_link: None,
        added_at: now_unix(),
        network: network_col.clone(),
        header_type: te_header,
        host: te_host,
        path: te_path,
        tls: tls_mode,
        sni,
        alpn,
        fingerprint,
        allow_insecure,
        public_key,
        short_id,
        spider_x,
        mldsa65_verify,
        ech_config_list,
        ..Profile::default()
    };

    match protocol {
        Protocol::Vmess => {
            let uuid = uuid_col(row, cols).ok_or("missing uuid")?;
            p.uuid = Some(uuid);
            p.encryption = Some(
                jstr(&pe, &["VmessSecurity"])
                    .or_else(|| col_trimmed(row, cols, "Security"))
                    .unwrap_or_else(|| "auto".to_string()),
            );
            p.alter_id = j_u16(&pe, &["AlterId"])
                .or_else(|| col_i64(row, cols, "AlterId").and_then(|v| u16::try_from(v).ok()))
                .unwrap_or(0);
            if p.network == "grpc" {
                p.service_name = grpc_service.or_else(|| p.path.clone());
                if let Some(authority) = grpc_authority {
                    p.host = Some(authority);
                }
                p.mode = grpc_mode;
            } else {
                p.mode = None;
                p.xhttp_extra = None;
            }
        }
        Protocol::Vless => {
            let uuid = uuid_col(row, cols).ok_or("missing uuid")?;
            p.uuid = Some(uuid);
            p.encryption =
                Some(jstr(&pe, &["VlessEncryption"]).unwrap_or_else(|| "none".to_string()));
            p.flow = jstr(&pe, &["Flow"]);
            if p.network == "grpc" {
                p.service_name = grpc_service.or_else(|| p.path.clone());
                if let Some(authority) = grpc_authority {
                    p.host = Some(authority);
                }
                p.mode = grpc_mode;
                p.xhttp_extra = None;
            } else if p.network == "xhttp" {
                p.mode = xhttp_mode;
                p.xhttp_extra = xhttp_extra;
            } else {
                p.mode = None;
                p.xhttp_extra = None;
            }
        }
        Protocol::Trojan => {
            let password = password_col.ok_or("missing password")?;
            p.password = Some(password);
            p.flow = jstr(&pe, &["Flow"]);
            if p.network == "grpc" {
                p.service_name = grpc_service.or_else(|| p.path.clone());
                if let Some(authority) = grpc_authority {
                    p.host = Some(authority);
                }
                p.mode = grpc_mode;
            } else {
                p.mode = None;
            }
            p.xhttp_extra = None;
        }
        Protocol::Shadowsocks => {
            let method = jstr(&pe, &["SsMethod"])
                .map(|s| s.to_ascii_lowercase())
                .ok_or("missing Shadowsocks method")?;
            let password = password_col.ok_or("missing Shadowsocks password")?;
            p.method = Some(method);
            p.password = Some(password);
            p.network = "tcp".to_string();
            p.tls = TlsMode::None;
            p.host = None;
            p.path = None;
            p.header_type = None;
            p.mode = None;
            p.xhttp_extra = None;
            p.sni = None;
            p.alpn.clear();
        }
        Protocol::Socks => {
            p.username = username;
            p.password = password_col;
            p.network = "tcp".to_string();
            p.tls = TlsMode::None;
            p.host = None;
            p.path = None;
            p.header_type = None;
            p.mode = None;
            p.xhttp_extra = None;
            p.sni = None;
        }
        Protocol::Hysteria2 => {
            let password = password_col.ok_or("missing Hysteria2 password")?;
            p.password = Some(password);
            p.tls = TlsMode::Tls;
            p.network = "quic".to_string();
            p.host = None;
            p.path = None;
            p.header_type = None;
            p.mode = None;
            p.xhttp_extra = None;
            if let Some(salamander) = jstr(&pe, &["SalamanderPass"]) {
                let pass = pct_decode(salamander.trim());
                if !pass.is_empty() {
                    p.obfs = Some("salamander".to_string());
                    p.obfs_password = Some(pass);
                }
            }
            p.ports = jstr(&pe, &["Ports"]).or_else(|| col_trimmed(row, cols, "Ports"));
        }
        Protocol::WireGuard => {
            let private_key = password_col.ok_or("missing WireGuard private key")?;
            let peer_public = jstr(&pe, &["WgPublicKey"]).ok_or("missing WireGuard public key")?;
            let addrs_raw =
                jstr(&pe, &["WgInterfaceAddress"]).ok_or("missing WireGuard address")?;
            let addrs: Vec<String> = addrs_raw
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(normalize_cidr)
                .collect();
            if addrs.is_empty() {
                return Err("missing WireGuard address".to_string());
            }
            p.private_key = Some(private_key);
            p.peer_public_key = Some(peer_public);
            p.preshared_key = jstr(&pe, &["WgPresharedKey"]);
            p.local_address = addrs;
            p.reserved = match jstr(&pe, &["WgReserved"]) {
                Some(s) => parse_reserved(&s).unwrap_or_default(),
                None => Vec::new(),
            };
            p.mtu = jstr(&pe, &["WgMtu"])
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|v| *v > 0);
            p.dns = jstr(&pe, &["WgDns"])
                .map(|s| {
                    s.split(',')
                        .map(|part| part.trim().to_string())
                        .filter(|part| !part.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            p.network = "udp".to_string();
            p.tls = TlsMode::None;
            p.host = None;
            p.path = None;
            p.header_type = None;
            p.mode = None;
            p.xhttp_extra = None;
            p.sni = None;
            p.alpn.clear();
        }
        Protocol::Http => {
            p.username = username;
            p.password = password_col;
            p.network = "tcp".to_string();
            p.host = None;
            p.path = None;
            p.header_type = None;
            p.mode = None;
            p.xhttp_extra = None;
        }
        Protocol::AnyTls => {
            let password = password_col.ok_or("missing AnyTLS password")?;
            p.password = Some(password);
            p.tls = TlsMode::Tls;
            p.network = "tcp".to_string();
            p.host = None;
            p.path = None;
            p.header_type = None;
            p.mode = None;
            p.xhttp_extra = None;
        }
        Protocol::Tuic => {
            let uuid = uuid_col(row, cols).ok_or("missing TUIC uuid")?;
            let password = password_col.ok_or("missing TUIC password")?;
            p.uuid = Some(uuid);
            p.password = Some(password);
            p.tls = TlsMode::Tls;
            p.network = "quic".to_string();
            p.host = None;
            p.path = None;
            p.header_type = None;
            p.mode = None;
            p.xhttp_extra = None;
        }
        Protocol::Naive => {
            let password = password_col.ok_or("missing Naive password")?;
            p.password = Some(password);
            p.username = username;
            p.tls = TlsMode::Tls;
            if p.network.is_empty() || p.network == "udp" {
                p.network = "tcp".to_string();
            }
            p.host = None;
            p.path = None;
            p.header_type = None;
            p.mode = None;
            p.xhttp_extra = None;
        }
        Protocol::Masque => {
            p.username = username;
            p.password = password_col;
            p.tls = TlsMode::Tls;
            p.network = "quic".to_string();
            p.host = None;
            p.path = None;
            p.header_type = None;
            p.mode = None;
            p.xhttp_extra = None;
        }
        _ => return Err("unsupported protocol".to_string()),
    }

    p.detour = col_trimmed(row, cols, "PrevProfile")
        .or_else(|| col_trimmed(row, cols, "PrevProxy"))
        .or_else(|| jstr(&pe, &["PrevProxy", "PrevProfile"]));
    p.next_proxy = col_trimmed(row, cols, "NextProfile")
        .or_else(|| col_trimmed(row, cols, "NextProxy"))
        .or_else(|| jstr(&pe, &["NextProxy", "NextProfile"]));

    p.assign_id();
    Ok(RawProfile {
        vn_subid,
        profile: p,
    })
}

/// Read the v2rayN database read-only and return the imported entities as if
/// merged into an empty state.
pub fn read_v2rayn(db_path: &Path) -> Result<ImportResult, V2rayNError> {
    let mut state = PersistedState::default();
    let summary = import_to_state(&mut state, db_path)?;
    Ok(ImportResult {
        subscriptions: state.subscriptions,
        profiles: state.profiles,
        summary,
    })
}

/// Merge the v2rayN database read-only into `state`:
/// remote subscriptions are deduped by URL (name/usage updated), local groups
/// by name, profiles by [`Profile::dedupe_key`], and profiles are mapped to
/// their Bifrost subscription ids.
pub fn import_to_state(
    state: &mut PersistedState,
    db_path: &Path,
) -> Result<ImportSummary, V2rayNError> {
    let raw = read_raw(db_path)?;
    let mut summary = ImportSummary {
        invalid_rows_skipped: raw.invalid_rows,
        profiles_skipped: raw.invalid_rows,
        ..ImportSummary::default()
    };

    let mut vn_to_sub: HashMap<String, String> = HashMap::new();
    for raw_sub in raw.subs {
        let RawSubscription { vn_id, mut sub } = raw_sub;
        match sub.kind {
            SubKind::Remote => {
                if let Some(existing) = state
                    .subscriptions
                    .iter_mut()
                    .find(|s| s.kind == SubKind::Remote && s.url.trim() == sub.url.trim())
                {
                    if !sub.name.trim().is_empty() {
                        existing.name = sub.name.clone();
                    }
                    if sub.usage.is_some() {
                        existing.usage = sub.usage;
                    }
                    if existing.update_interval_hours.is_none() {
                        existing.update_interval_hours = sub.update_interval_hours;
                    }
                    summary.subscriptions_updated += 1;
                    vn_to_sub.insert(vn_id, existing.id.clone());
                } else {
                    let base_id = if sub.id.trim().is_empty() {
                        stable_id("s", &sub.url)
                    } else {
                        sub.id.clone()
                    };
                    let mut id = base_id.clone();
                    let mut n = 2usize;
                    while state.subscriptions.iter().any(|s| s.id == id) {
                        id = format!("{base_id}-{n}");
                        n += 1;
                    }
                    sub.id = id.clone();
                    state.subscriptions.push(sub);
                    summary.subscriptions_added += 1;
                    vn_to_sub.insert(vn_id, id);
                }
            }
            SubKind::Local => {
                if let Some(existing) = state
                    .subscriptions
                    .iter()
                    .find(|s| s.kind == SubKind::Local && s.name == sub.name)
                {
                    vn_to_sub.insert(vn_id, existing.id.clone());
                } else {
                    let base_id = if sub.id.trim().is_empty() {
                        stable_id("s", &format!("local:{}:{vn_id}", sub.name))
                    } else {
                        sub.id.clone()
                    };
                    let mut id = base_id.clone();
                    let mut n = 2usize;
                    while state.subscriptions.iter().any(|s| s.id == id) {
                        id = format!("{base_id}-{n}");
                        n += 1;
                    }
                    sub.id = id.clone();
                    state.subscriptions.push(sub);
                    summary.subscriptions_added += 1;
                    vn_to_sub.insert(vn_id, id);
                }
            }
        }
    }

    let mut seen_keys: HashSet<String> = state.profiles.iter().map(|p| p.dedupe_key()).collect();
    let mut used_ids: HashSet<String> = state.profiles.iter().map(|p| p.id.clone()).collect();
    for raw_profile in raw.profiles {
        let RawProfile {
            vn_subid,
            mut profile,
        } = raw_profile;
        let key = profile.dedupe_key();
        if seen_keys.contains(&key) {
            summary.profiles_skipped += 1;
            continue;
        }
        profile.sub_id = vn_to_sub.get(&vn_subid).cloned();
        let base_id = if profile.id.trim().is_empty() {
            profile.compute_id()
        } else {
            profile.id.clone()
        };
        let mut id = base_id.clone();
        let mut n = 2usize;
        while used_ids.contains(&id) {
            id = format!("{base_id}-{n}");
            n += 1;
        }
        profile.id = id.clone();
        used_ids.insert(id);
        seen_keys.insert(key);
        state.profiles.push(profile);
        summary.profiles_added += 1;
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{PoolOptions, build_singbox_pool, is_connectable, sing_box_supported};
    use crate::store::{load_state, save_state};
    use crate::subscription::{SubError, fetch_subscription, parse_subscription_body};
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};

    static FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);
    const UUID: &str = "11111111-2222-3333-4444-555555555555";
    const UUID2: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
    const PBK: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    const STD_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

    fn temp_dir(name: &str) -> PathBuf {
        let n = FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "bifrost-v2rayn-test-{}-{}-{}",
            std::process::id(),
            name,
            n
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS "SubItem" (
"Id" varchar primary key not null ,
"Remarks" varchar ,
"Url" varchar ,
"MoreUrl" varchar ,
"Enabled" integer ,
"UserAgent" varchar ,
"Sort" integer ,
"Filter" varchar ,
"AutoUpdateInterval" integer ,
"UpdateTime" integer ,
"ConvertTarget" varchar ,
"PrevProfile" varchar ,
"NextProfile" varchar ,
"PreSocksPort" integer ,
"Memo" varchar ,
"CustomCoreType" integer , "RequestHeaders" varchar, "PreResolver" varchar, "SubItemType" integer);
CREATE TABLE IF NOT EXISTS "ProfileItem" (
"IndexId" varchar primary key not null ,
"ConfigType" integer ,
"CoreType" integer ,
"ConfigVersion" integer ,
"Subid" varchar ,
"IsSub" integer ,
"PreSocksPort" integer ,
"DisplayLog" integer ,
"Remarks" varchar ,
"Address" varchar ,
"Port" integer ,
"Password" varchar ,
"Username" varchar ,
"Network" varchar ,
"HeaderType" varchar ,
"RequestHost" varchar ,
"Path" varchar ,
"StreamSecurity" varchar ,
"AllowInsecure" varchar ,
"Sni" varchar ,
"Alpn" varchar ,
"Fingerprint" varchar ,
"PublicKey" varchar ,
"ShortId" varchar ,
"SpiderX" varchar ,
"Mldsa65Verify" varchar ,
"Extra" varchar ,
"MuxEnabled" integer ,
"Cert" varchar ,
"CertSha" varchar ,
"EchConfigList" varchar ,
"VerifyPeerCertByName" varchar ,
"Finalmask" varchar ,
"ProtoExtra" varchar ,
"TransportExtra" varchar ,
"Ports" varchar ,
"AlterId" integer ,
"Flow" varchar ,
"Id" varchar ,
"Security" varchar );
"#;

    struct Fixture {
        dir: PathBuf,
        db: PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn insert_profile(conn: &Connection, idx: &str, values: &[(&str, Value)]) {
        let mut cols: Vec<String> = vec!["IndexId".into()];
        let mut vals: Vec<Value> = vec![Value::Text(idx.into())];
        for (k, v) in values {
            cols.push((*k).to_string());
            vals.push(v.clone());
        }
        let placeholders = vec!["?"; cols.len()].join(",");
        let sql = format!(
            "INSERT INTO ProfileItem ({}) VALUES ({})",
            cols.iter()
                .map(|c| format!("\"{c}\""))
                .collect::<Vec<_>>()
                .join(","),
            placeholders
        );
        let params: Vec<&dyn rusqlite::ToSql> =
            vals.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
        conn.execute(&sql, params.as_slice()).unwrap();
    }

    fn insert_sub(
        conn: &Connection,
        id: &str,
        remarks: &str,
        url: &str,
        enabled: i64,
        sort: i64,
        update: i64,
    ) {
        conn.execute(
            "INSERT INTO SubItem (Id, Remarks, Url, Enabled, Sort, UpdateTime, SubItemType) VALUES (?,?,?,?,?,?,?)",
            rusqlite::params![id, remarks, url, enabled, sort, update, if url.is_empty() { 1 } else { 2 }],
        )
        .unwrap();
    }

    fn t(s: &str) -> Value {
        Value::Text(s.to_string())
    }

    fn build_fixture() -> Fixture {
        let dir = temp_dir("fixture");
        let db = dir.join("guiNDB.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        insert_sub(
            &conn,
            "sub-remote",
            "Remote Sub",
            "https://sub.example.net/list.txt",
            1,
            1,
            1_700_000_000,
        );
        insert_sub(&conn, "sub-local", "Local Group", "", 1, 2, 0);
        // Duplicate remote URL in v2rayN should merge on import.
        insert_sub(
            &conn,
            "sub-remote-dup",
            "Remote Sub Duplicate",
            "https://sub.example.net/list.txt",
            1,
            3,
            0,
        );

        // 1: VMess ws + tls, path/host percent encoded, alpn percent encoded.
        insert_profile(
            &conn,
            "p1",
            &[
                ("ConfigType", Value::Integer(1)),
                ("Subid", t("sub-remote")),
                ("Remarks", t("VMess WS")),
                ("Address", t("vm.example.net")),
                ("Port", Value::Integer(443)),
                ("Password", t(UUID)),
                ("Network", t("ws")),
                ("StreamSecurity", t("tls")),
                ("Sni", t("vm.example.net")),
                ("Alpn", t("h2%2Chttp%2F1.1")),
                ("Fingerprint", t("chrome")),
                ("ProtoExtra", t(r#"{"AlterId":"0","VmessSecurity":"auto"}"#)),
                (
                    "TransportExtra",
                    t(r#"{"Host":"cdn.example.net","Path":"%2Fws","RawHeaderType":"none"}"#),
                ),
            ],
        );
        // 2: Shadowsocks
        insert_profile(
            &conn,
            "p2",
            &[
                ("ConfigType", Value::Integer(3)),
                ("Subid", t("sub-remote")),
                ("Remarks", t("SS Node")),
                ("Address", t("ss.example.net")),
                ("Port", Value::Integer(8388)),
                ("Password", t("ss-secret")),
                ("ProtoExtra", t(r#"{"SsMethod":"aes-256-gcm"}"#)),
            ],
        );
        // 3: SOCKS
        insert_profile(
            &conn,
            "p3",
            &[
                ("ConfigType", Value::Integer(4)),
                ("Subid", t("sub-local")),
                ("Remarks", t("SOCKS Node")),
                ("Address", t("203.0.113.10")),
                ("Port", Value::Integer(1080)),
                ("Password", t("socks-pass")),
                ("Username", t("socks-user")),
            ],
        );
        // 4: VLESS reality vision raw
        insert_profile(
            &conn,
            "p4",
            &[
                ("ConfigType", Value::Integer(5)),
                ("Subid", t("sub-remote")),
                ("Remarks", t("VLESS Reality")),
                ("Address", t("203.0.113.20")),
                ("Port", Value::Integer(443)),
                ("Password", t(UUID2)),
                ("Network", t("raw")),
                ("StreamSecurity", t("reality")),
                ("Sni", t("www.example.com")),
                ("Alpn", t("h2")),
                ("Fingerprint", t("chrome")),
                ("PublicKey", t(PBK)),
                ("ShortId", t("0123abcd")),
                ("SpiderX", t("%2F")),
                (
                    "ProtoExtra",
                    t(r#"{"Flow":"xtls-rprx-vision","VlessEncryption":"none"}"#),
                ),
                (
                    "TransportExtra",
                    t(r#"{"RawHeaderType":"none","Host":"","Path":""}"#),
                ),
            ],
        );
        // 5: VLESS xhttp tls with percent-encoded XhttpExtra
        insert_profile(
            &conn,
            "p5",
            &[
                ("ConfigType", Value::Integer(5)),
                ("Subid", t("sub-remote")),
                ("Remarks", t("VLESS XHTTP")),
                ("Address", t("xh.example.net")),
                ("Port", Value::Integer(443)),
                ("Password", t(UUID)),
                ("Network", t("xhttp")),
                ("StreamSecurity", t("tls")),
                ("Sni", t("xh.example.net")),
                ("Alpn", t("h3%2Ch2")),
                ("Fingerprint", t("firefox")),
                ("ProtoExtra", t(r#"{"Flow":"","VlessEncryption":"none"}"#)),
                (
                    "TransportExtra",
                    t(
                        r#"{"Host":"cdn.example.net","Path":"%2Fassignment","XhttpMode":"packet-up","XhttpExtra":"%7B%22xPaddingBytes%22%3A%22100-1000%22%2C%22scMaxEachPostBytes%22%3A1000000%7D"}"#,
                    ),
                ),
            ],
        );
        // 6: VLESS raw with headerType http (xray-only)
        insert_profile(
            &conn,
            "p6",
            &[
                ("ConfigType", Value::Integer(5)),
                ("Subid", t("sub-remote")),
                ("Remarks", t("VLESS TCP HTTP")),
                ("Address", t("tcp.example.net")),
                ("Port", Value::Integer(443)),
                ("Password", t(UUID)),
                ("Network", t("raw")),
                ("StreamSecurity", t("tls")),
                ("Sni", t("tcp.example.net")),
                ("ProtoExtra", t(r#"{"Flow":"","VlessEncryption":"none"}"#)),
                (
                    "TransportExtra",
                    t(r#"{"RawHeaderType":"http","Host":"cdn.example.net","Path":"%2Fobfs"}"#),
                ),
            ],
        );
        // 7: VLESS grpc
        insert_profile(
            &conn,
            "p7",
            &[
                ("ConfigType", Value::Integer(5)),
                ("Subid", t("sub-remote")),
                ("Remarks", t("VLESS GRPC")),
                ("Address", t("grpc.example.net")),
                ("Port", Value::Integer(443)),
                ("Password", t(UUID)),
                ("Network", t("grpc")),
                ("StreamSecurity", t("tls")),
                ("Sni", t("grpc.example.net")),
                ("Fingerprint", t("chrome")),
                ("ProtoExtra", t(r#"{"Flow":"","VlessEncryption":"none"}"#)),
                (
                    "TransportExtra",
                    t(
                        r#"{"GrpcServiceName":"svc","GrpcAuthority":"auth.example.net","GrpcMode":"gun"}"#,
                    ),
                ),
            ],
        );
        // 8: Trojan
        insert_profile(
            &conn,
            "p8",
            &[
                ("ConfigType", Value::Integer(6)),
                ("Subid", t("sub-remote")),
                ("Remarks", t("Trojan Node")),
                ("Address", t("tr.example.net")),
                ("Port", Value::Integer(443)),
                ("Password", t("trojan-secret")),
                ("Network", t("raw")),
                ("StreamSecurity", t("tls")),
                ("Sni", t("tr.example.net")),
                ("Alpn", t("h2")),
                ("Fingerprint", t("chrome")),
                ("ProtoExtra", t(r#"{"Flow":""}"#)),
                ("TransportExtra", t(r#"{"RawHeaderType":"none"}"#)),
            ],
        );
        // 9: Hysteria2 with obfs + ports + allowInsecure
        insert_profile(
            &conn,
            "p9",
            &[
                ("ConfigType", Value::Integer(7)),
                ("Subid", t("sub-remote")),
                ("Remarks", t("Hy2 Node")),
                ("Address", t("hy2.example.net")),
                ("Port", Value::Integer(443)),
                ("Password", t("hy2-secret")),
                ("StreamSecurity", t("tls")),
                ("AllowInsecure", t("true")),
                ("Sni", t("hy2.example.net")),
                (
                    "ProtoExtra",
                    t(r#"{"SalamanderPass":"%40obfsp","Ports":"20000-30000"}"#),
                ),
            ],
        );
        // 10: WireGuard
        insert_profile(
            &conn,
            "p10",
            &[
                ("ConfigType", Value::Integer(9)),
                ("Subid", t("sub-remote")),
                ("Remarks", t("WG Node")),
                ("Address", t("wg.example.net")),
                ("Port", Value::Integer(51820)),
                ("Password", t(STD_KEY)),
                (
                    "ProtoExtra",
                    t(
                        r#"{"WgPublicKey":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=","WgPresharedKey":"","WgInterfaceAddress":"172.16.0.2/32,fd00::2/128","WgReserved":"1,2,3","WgMtu":"1420","WgDns":"1.1.1.1, 2606:4700:4700::1111"}"#,
                    ),
                ),
            ],
        );
        // 11: HTTP TLS
        insert_profile(
            &conn,
            "p11",
            &[
                ("ConfigType", Value::Integer(10)),
                ("Subid", t("sub-local")),
                ("Remarks", t("HTTP Node")),
                ("Address", t("http.example.net")),
                ("Port", Value::Integer(8443)),
                ("Password", t("http-pass")),
                ("Username", t("http-user")),
                ("StreamSecurity", t("tls")),
                ("Sni", t("http.example.net")),
            ],
        );
        // 12: AnyTLS
        insert_profile(
            &conn,
            "p12",
            &[
                ("ConfigType", Value::Integer(11)),
                ("Subid", t("sub-local")),
                ("Remarks", t("AnyTLS Node")),
                ("Address", t("any.example.net")),
                ("Port", Value::Integer(443)),
                ("Password", t("any-secret")),
                ("StreamSecurity", t("tls")),
                ("Sni", t("any.example.net")),
                ("Alpn", t("h2%2Chttp%2F1.1")),
                ("Fingerprint", t("chrome")),
            ],
        );
        // 13: VMess raw with headerType http (xray-only), minimal transport extra
        insert_profile(
            &conn,
            "p13",
            &[
                ("ConfigType", Value::Integer(1)),
                ("Subid", t("sub-remote")),
                ("Remarks", t("VMess TCP")),
                ("Address", t("vm2.example.net")),
                ("Port", Value::Integer(8080)),
                ("Password", t(UUID)),
                ("Network", t("raw")),
                (
                    "ProtoExtra",
                    t(r#"{"AlterId":0,"VmessSecurity":"aes-128-gcm"}"#),
                ),
                (
                    "TransportExtra",
                    t(r#"{"Host":"vm2.example.net","Path":"%2F","RawHeaderType":"http"}"#),
                ),
            ],
        );
        // 14: Duplicate of p2 under another remark -> dedupe on import.
        insert_profile(
            &conn,
            "p14",
            &[
                ("ConfigType", Value::Integer(3)),
                ("Subid", t("sub-local")),
                ("Remarks", t("SS Duplicate")),
                ("Address", t("ss.example.net")),
                ("Port", Value::Integer(8388)),
                ("Password", t("ss-secret")),
                ("ProtoExtra", t(r#"{"SsMethod":"aes-256-gcm"}"#)),
            ],
        );
        // Invalid placeholders: Port 0 (like the real DB), empty Address,
        // unknown ConfigType, missing credentials.
        insert_profile(
            &conn,
            "bad1",
            &[
                ("ConfigType", Value::Integer(1)),
                ("Subid", t("sub-remote")),
                ("Remarks", t("Placeholder")),
                ("Address", t("placeholder.example.net")),
                ("Port", Value::Integer(0)),
                ("Password", t(UUID)),
            ],
        );
        insert_profile(
            &conn,
            "bad2",
            &[
                ("ConfigType", Value::Integer(5)),
                ("Subid", t("sub-remote")),
                ("Remarks", t("No Address")),
                ("Address", t("")),
                ("Port", Value::Integer(443)),
                ("Password", t(UUID)),
            ],
        );
        insert_profile(
            &conn,
            "bad3",
            &[
                ("ConfigType", Value::Integer(2)),
                ("Subid", t("sub-remote")),
                ("Remarks", t("Unknown Type")),
                ("Address", t("unknown.example.net")),
                ("Port", Value::Integer(443)),
            ],
        );
        insert_profile(
            &conn,
            "bad4",
            &[
                ("ConfigType", Value::Integer(3)),
                ("Subid", t("sub-remote")),
                ("Remarks", t("Missing Password")),
                ("Address", t("ss2.example.net")),
                ("Port", Value::Integer(8388)),
                ("ProtoExtra", t(r#"{"SsMethod":"aes-256-gcm"}"#)),
            ],
        );
        // Malformed JSON extras must not panic; VMess still maps with defaults.
        insert_profile(
            &conn,
            "p15",
            &[
                ("ConfigType", Value::Integer(1)),
                ("Subid", t("sub-local")),
                ("Remarks", t("Malformed Extra")),
                ("Address", t("vm3.example.net")),
                ("Port", Value::Integer(8080)),
                ("Password", t(UUID)),
                ("ProtoExtra", t("{not json")),
                ("TransportExtra", t("also not json")),
            ],
        );
        Fixture { dir, db }
    }

    #[test]
    fn schema_test_fixture_import_maps_all_types() {
        let fx = build_fixture();
        let before = std::fs::read(&fx.db).unwrap();
        let result = read_v2rayn(&fx.db).unwrap();
        let after = std::fs::read(&fx.db).unwrap();
        assert_eq!(before, after, "import must not modify the database file");

        // 3 v2rayN subs, duplicate remote merged => 2 unique subs.
        assert_eq!(result.subscriptions.len(), 2);
        assert_eq!(result.summary.subscriptions_added, 2);
        assert_eq!(result.summary.subscriptions_updated, 1);
        let remote = result
            .subscriptions
            .iter()
            .find(|s| s.kind == SubKind::Remote)
            .unwrap();
        assert_eq!(remote.url, "https://sub.example.net/list.txt");
        assert_eq!(remote.id, stable_id("s", &remote.url));
        assert_eq!(remote.updated_at, Some(1_700_000_000));
        assert!(remote.enabled);
        let local = result
            .subscriptions
            .iter()
            .find(|s| s.kind == SubKind::Local)
            .unwrap();
        assert_eq!(local.name, "Local Group");
        assert_eq!(local.url, "");
        assert_eq!(local.id, stable_id("s", "local:Local Group:sub-local"));

        // Valid unique profiles: p1..p13 + p15 = 14; duplicate p14 skipped;
        // 4 invalid rows skipped.
        assert_eq!(result.summary.invalid_rows_skipped, 4);
        assert_eq!(result.summary.profiles_skipped, 4 + 1);
        assert_eq!(result.profiles.len(), 14);
        assert_eq!(result.summary.profiles_added, 14);

        let by_remarks = |name: &str| {
            result
                .profiles
                .iter()
                .find(|p| p.remarks == name)
                .unwrap_or_else(|| panic!("missing profile {name}"))
        };

        let vm = by_remarks("VMess WS");
        assert_eq!(vm.protocol, Protocol::Vmess);
        assert_eq!(vm.address, "vm.example.net");
        assert_eq!(vm.port, 443);
        assert_eq!(vm.uuid.as_deref(), Some(UUID));
        assert_eq!(vm.encryption.as_deref(), Some("auto"));
        assert_eq!(vm.network, "ws");
        assert_eq!(vm.tls, TlsMode::Tls);
        assert_eq!(vm.host.as_deref(), Some("cdn.example.net"));
        assert_eq!(vm.path.as_deref(), Some("/ws"));
        assert_eq!(vm.sni.as_deref(), Some("vm.example.net"));
        assert_eq!(vm.alpn, vec!["h2", "http/1.1"]);
        assert_eq!(vm.fingerprint.as_deref(), Some("chrome"));
        assert_eq!(vm.sub_id.as_deref(), Some(remote.id.as_str()));
        assert_eq!(vm.raw_link, None);
        assert_eq!(vm.id, vm.compute_id());

        let ss = by_remarks("SS Node");
        assert_eq!(ss.protocol, Protocol::Shadowsocks);
        assert_eq!(ss.method.as_deref(), Some("aes-256-gcm"));
        assert_eq!(ss.password.as_deref(), Some("ss-secret"));
        assert_eq!(ss.network, "tcp");
        assert_eq!(ss.tls, TlsMode::None);

        let socks = by_remarks("SOCKS Node");
        assert_eq!(socks.protocol, Protocol::Socks);
        assert_eq!(socks.username.as_deref(), Some("socks-user"));
        assert_eq!(socks.password.as_deref(), Some("socks-pass"));
        assert_eq!(socks.sub_id.as_deref(), Some(local.id.as_str()));

        let vless_r = by_remarks("VLESS Reality");
        assert_eq!(vless_r.protocol, Protocol::Vless);
        assert_eq!(vless_r.uuid.as_deref(), Some(UUID2));
        assert_eq!(vless_r.network, "tcp"); // raw normalized
        assert_eq!(vless_r.tls, TlsMode::Reality);
        assert_eq!(vless_r.flow.as_deref(), Some("xtls-rprx-vision"));
        assert_eq!(vless_r.encryption.as_deref(), Some("none"));
        assert_eq!(vless_r.sni.as_deref(), Some("www.example.com"));
        assert_eq!(vless_r.public_key.as_deref(), Some(PBK));
        assert_eq!(vless_r.short_id.as_deref(), Some("0123abcd"));
        assert_eq!(vless_r.spider_x.as_deref(), Some("/"));
        assert_eq!(vless_r.alpn, vec!["h2"]);

        let vless_x = by_remarks("VLESS XHTTP");
        assert_eq!(vless_x.network, "xhttp");
        assert_eq!(vless_x.header_type, None);
        assert_eq!(vless_x.path.as_deref(), Some("/assignment"));
        assert_eq!(vless_x.host.as_deref(), Some("cdn.example.net"));
        assert_eq!(vless_x.mode.as_deref(), Some("packet-up"));
        assert_eq!(
            vless_x.xhttp_extra.as_deref(),
            Some(r#"{"xPaddingBytes":"100-1000","scMaxEachPostBytes":1000000}"#)
        );
        assert_eq!(vless_x.alpn, vec!["h3", "h2"]);

        let tcp_http = by_remarks("VLESS TCP HTTP");
        assert_eq!(tcp_http.network, "tcp");
        assert_eq!(tcp_http.header_type.as_deref(), Some("http"));
        assert_eq!(tcp_http.path.as_deref(), Some("/obfs"));
        assert_eq!(tcp_http.host.as_deref(), Some("cdn.example.net"));

        let grpc = by_remarks("VLESS GRPC");
        assert_eq!(grpc.network, "grpc");
        assert_eq!(grpc.service_name.as_deref(), Some("svc"));
        assert_eq!(grpc.host.as_deref(), Some("auth.example.net"));
        assert_eq!(grpc.mode.as_deref(), Some("gun"));

        let tr = by_remarks("Trojan Node");
        assert_eq!(tr.protocol, Protocol::Trojan);
        assert_eq!(tr.password.as_deref(), Some("trojan-secret"));
        assert_eq!(tr.tls, TlsMode::Tls);
        assert_eq!(tr.alpn, vec!["h2"]);

        let hy = by_remarks("Hy2 Node");
        assert_eq!(hy.protocol, Protocol::Hysteria2);
        assert_eq!(hy.password.as_deref(), Some("hy2-secret"));
        assert_eq!(hy.tls, TlsMode::Tls);
        assert_eq!(hy.network, "quic");
        assert!(hy.allow_insecure);
        assert_eq!(hy.obfs.as_deref(), Some("salamander"));
        assert_eq!(hy.obfs_password.as_deref(), Some("@obfsp"));
        assert_eq!(hy.ports.as_deref(), Some("20000-30000"));

        let wg = by_remarks("WG Node");
        assert_eq!(wg.protocol, Protocol::WireGuard);
        assert_eq!(wg.private_key.as_deref(), Some(STD_KEY));
        assert_eq!(wg.peer_public_key.as_deref(), Some(STD_KEY));
        assert_eq!(wg.preshared_key, None);
        assert_eq!(wg.local_address, vec!["172.16.0.2/32", "fd00::2/128"]);
        assert_eq!(wg.reserved, vec![1, 2, 3]);
        assert_eq!(wg.mtu, Some(1420));
        assert_eq!(wg.dns, vec!["1.1.1.1", "2606:4700:4700::1111"]);
        assert_eq!(wg.network, "udp");

        let http = by_remarks("HTTP Node");
        assert_eq!(http.protocol, Protocol::Http);
        assert_eq!(http.username.as_deref(), Some("http-user"));
        assert_eq!(http.password.as_deref(), Some("http-pass"));
        assert_eq!(http.tls, TlsMode::Tls);
        assert_eq!(http.sni.as_deref(), Some("http.example.net"));

        let any = by_remarks("AnyTLS Node");
        assert_eq!(any.protocol, Protocol::AnyTls);
        assert_eq!(any.password.as_deref(), Some("any-secret"));
        assert_eq!(any.tls, TlsMode::Tls);
        assert_eq!(any.alpn, vec!["h2", "http/1.1"]);

        let vm2 = by_remarks("VMess TCP");
        assert_eq!(vm2.network, "tcp");
        assert_eq!(vm2.encryption.as_deref(), Some("aes-128-gcm"));
        assert_eq!(vm2.header_type.as_deref(), Some("http"));
        assert!(crate::config::xray_required(vm2));

        // Malformed extras still map a usable VMess profile with defaults.
        let malformed = by_remarks("Malformed Extra");
        assert_eq!(malformed.protocol, Protocol::Vmess);
        assert_eq!(malformed.uuid.as_deref(), Some(UUID));
        assert_eq!(malformed.encryption.as_deref(), Some("auto"));
        assert_eq!(malformed.network, "tcp");
        assert_eq!(malformed.sub_id.as_deref(), Some(local.id.as_str()));
    }

    #[test]
    fn fixture_maps_naive_masque_tuic_and_custom_config() {
        let fx = build_fixture();
        {
            let conn = Connection::open(&fx.db).unwrap();
            insert_profile(
                &conn,
                "n1",
                &[
                    ("ConfigType", Value::Integer(12)),
                    ("Subid", t("sub-local")),
                    ("Remarks", t("Naive Node")),
                    ("Address", t("naive.example.net")),
                    ("Port", Value::Integer(443)),
                    ("Username", t("naive-user")),
                    ("Password", t("naive-pass")),
                    ("Sni", t("naive.example.net")),
                ],
            );
            insert_profile(
                &conn,
                "m1",
                &[
                    ("ConfigType", Value::Integer(13)),
                    ("Subid", t("sub-local")),
                    ("Remarks", t("MASQUE Node")),
                    ("Address", t("masque.example.net")),
                    ("Port", Value::Integer(443)),
                    ("Username", t("masque-user")),
                    ("Password", t("masque-pass")),
                    ("Sni", t("masque.example.net")),
                ],
            );
            insert_profile(
                &conn,
                "t1",
                &[
                    ("ConfigType", Value::Integer(8)),
                    ("Subid", t("sub-local")),
                    ("Remarks", t("TUIC Node")),
                    ("Address", t("tuic.example.net")),
                    ("Port", Value::Integer(443)),
                    ("Password", t(UUID)),
                    ("Username", t(UUID2)),
                ],
            );
            let custom = r#"{"outbounds":[{"type":"socks","tag":"proxy","server":"203.0.113.77","server_port":1080}]}"#;
            insert_profile(
                &conn,
                "c1",
                &[
                    ("ConfigType", Value::Integer(2)),
                    ("Subid", t("sub-local")),
                    ("Remarks", t("Custom Node")),
                    ("Extra", t(custom)),
                ],
            );
        }
        let result = read_v2rayn(&fx.db).unwrap();
        let by_remarks = |name: &str| {
            result
                .profiles
                .iter()
                .find(|p| p.remarks == name)
                .unwrap_or_else(|| panic!("missing profile {name}"))
        };
        let naive = by_remarks("Naive Node");
        assert_eq!(naive.protocol, Protocol::Naive);
        assert_eq!(naive.username.as_deref(), Some("naive-user"));
        assert_eq!(naive.password.as_deref(), Some("naive-pass"));
        assert_eq!(naive.tls, TlsMode::Tls);
        assert!(sing_box_supported(naive).is_ok());

        let masque = by_remarks("MASQUE Node");
        assert_eq!(masque.protocol, Protocol::Masque);
        assert_eq!(masque.network, "quic");
        assert_eq!(masque.tls, TlsMode::Tls);
        assert!(!is_connectable(masque));

        let tuic = by_remarks("TUIC Node");
        assert_eq!(tuic.protocol, Protocol::Tuic);
        assert_eq!(tuic.password.as_deref(), Some(UUID));
        assert_eq!(tuic.network, "quic");

        let custom = by_remarks("Custom Node");
        assert_eq!(custom.protocol, Protocol::Custom);
        assert!(custom.raw_config.as_deref().unwrap().contains("outbounds"));
        assert_eq!(custom.address, "203.0.113.77");
        assert_eq!(custom.port, 1080);
        assert!(is_connectable(custom));
    }

    #[test]
    fn import_merges_existing_state_and_is_idempotent() {
        let fx = build_fixture();
        let mut state = PersistedState::default();
        // Existing remote subscription with the same URL should be updated.
        let mut existing_sub = Subscription::remote("Old Name", "https://sub.example.net/list.txt");
        existing_sub.usage = Some(crate::model::SubUsage {
            upload: 1,
            download: 2,
            total: 3,
            expire: None,
        });
        state.subscriptions.push(existing_sub.clone());
        // Existing local group should be reused by name.
        let local_existing = Subscription::local("Local Group");
        state.subscriptions.push(local_existing.clone());
        // Existing profile duplicate of "SS Node" must be skipped.
        let existing_profile = Profile {
            protocol: Protocol::Shadowsocks,
            address: "ss.example.net".into(),
            port: 8388,
            password: Some("ss-secret".into()),
            method: Some("aes-256-gcm".into()),
            remarks: "Already There".into(),
            id: "p-existing".into(),
            ..Profile::default()
        };
        state.profiles.push(existing_profile);

        let summary = import_to_state(&mut state, &fx.db).unwrap();
        assert_eq!(summary.subscriptions_added, 0);
        assert_eq!(summary.subscriptions_updated, 2); // remote matched both duplicate rows
        assert_eq!(summary.invalid_rows_skipped, 4);
        assert_eq!(summary.profiles_added, 13);
        assert_eq!(summary.profiles_skipped, 4 + 2);
        assert_eq!(state.subscriptions.len(), 2);
        let remote = state
            .subscriptions
            .iter()
            .find(|s| s.kind == SubKind::Remote)
            .unwrap();
        assert_eq!(remote.id, existing_sub.id);
        assert_eq!(remote.name, "Remote Sub Duplicate"); // name updated from import
        assert_eq!(remote.usage.unwrap().total, 3); // preserved existing usage
        let local = state
            .subscriptions
            .iter()
            .find(|s| s.kind == SubKind::Local)
            .unwrap();
        assert_eq!(local.id, local_existing.id);
        assert_eq!(state.profiles.len(), 14);
        // Imported profiles map to reused subscription ids.
        let imported = state
            .profiles
            .iter()
            .find(|p| p.remarks == "VMess WS")
            .unwrap();
        assert_eq!(imported.sub_id.as_deref(), Some(remote.id.as_str()));
        let imported_socks = state
            .profiles
            .iter()
            .find(|p| p.remarks == "SOCKS Node")
            .unwrap();
        assert_eq!(imported_socks.sub_id.as_deref(), Some(local.id.as_str()));
        // Existing profile untouched.
        assert!(state.profiles.iter().any(|p| p.id == "p-existing"));

        // Second import adds nothing.
        let total_before = state.profiles.len();
        let summary2 = import_to_state(&mut state, &fx.db).unwrap();
        assert_eq!(summary2.profiles_added, 0);
        assert_eq!(summary2.subscriptions_added, 0);
        assert_eq!(summary2.invalid_rows_skipped, 4);
        assert_eq!(summary2.profiles_skipped, 4 + 15);
        assert_eq!(state.profiles.len(), total_before);
        assert_eq!(state.subscriptions.len(), 2);
    }

    #[test]
    fn existing_profile_duplicate_skipped_by_dedupe_key() {
        let fx = build_fixture();
        let mut state = PersistedState::default();
        let mut p = Profile {
            protocol: Protocol::Trojan,
            address: "tr.example.net".into(),
            port: 443,
            password: Some("trojan-secret".into()),
            network: "tcp".into(),
            tls: TlsMode::Tls,
            sni: Some("tr.example.net".into()),
            alpn: vec!["h2".into()],
            fingerprint: Some("chrome".into()),
            flow: Some(String::new()), // None vs Some("") normalized in key as ""
            remarks: "Different remark".into(),
            id: "p-different".into(),
            ..Profile::default()
        };
        p.flow = None;
        state.profiles.push(p);
        let summary = import_to_state(&mut state, &fx.db).unwrap();
        assert_eq!(summary.profiles_added, 13);
        assert_eq!(summary.profiles_skipped, 4 + 2); // invalid + SS duplicate + trojan duplicate
        assert_eq!(
            state
                .profiles
                .iter()
                .filter(|x| x.remarks == "Trojan Node")
                .count(),
            0
        );
    }

    #[test]
    fn missing_db_returns_not_found() {
        let dir = temp_dir("missing");
        let missing = dir.join("nope.db");
        assert!(matches!(
            read_v2rayn(&missing),
            Err(V2rayNError::NotFound(_))
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_db_returns_error_without_panic() {
        let dir = temp_dir("invalid");
        let path = dir.join("garbage.db");
        std::fs::write(&path, b"this is not sqlite").unwrap();
        assert!(read_v2rayn(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn find_core(rel: &str) -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        let path = PathBuf::from(home)
            .join(".local/share/v2rayN/bin")
            .join(rel);
        path.exists().then_some(path)
    }

    fn err_kind(e: &crate::link::LinkError) -> &'static str {
        use crate::link::LinkError::*;
        match e {
            Empty => "Empty",
            UnsupportedScheme(_) => "UnsupportedScheme",
            InvalidSyntax(_) => "InvalidSyntax",
            InvalidBase64(_) => "InvalidBase64",
            InvalidJson(_) => "InvalidJson",
            MissingField(_) => "MissingField",
            InvalidPort(_) => "InvalidPort",
            InvalidValue { .. } => "InvalidValue",
            UnsupportedFormat(_) => "UnsupportedFormat",
        }
    }

    #[test]
    #[ignore = "live: reads the real v2rayN database read-only into a temp dir"]
    fn live_import_real_db() {
        let Some(db) = v2rayn_default_path() else {
            eprintln!("live: v2rayN database not found, skipping");
            return;
        };
        let mut state = PersistedState::default();
        let summary = import_to_state(&mut state, &db).unwrap();
        let mut by_proto: std::collections::BTreeMap<&'static str, usize> =
            std::collections::BTreeMap::new();
        for p in &state.profiles {
            *by_proto.entry(p.protocol.label()).or_default() += 1;
        }
        let sub_remote = state
            .subscriptions
            .iter()
            .filter(|s| s.kind == SubKind::Remote)
            .count();
        let sub_local = state.subscriptions.len() - sub_remote;
        println!(
            "live v2rayN: profiles={} subs={} (remote={sub_remote}, local={sub_local}) added={} skipped={} invalid_rows={} protocols={by_proto:?}",
            state.profiles.len(),
            state.subscriptions.len(),
            summary.profiles_added,
            summary.profiles_skipped,
            summary.invalid_rows_skipped
        );
        assert!(state.profiles.len() > 300, "expected > 300 profiles");
        assert!(
            summary.invalid_rows_skipped >= 10,
            "expected placeholder rows skipped"
        );
        assert!(sub_remote >= 7);
        assert!(state.profiles.iter().any(|p| p.network == "xhttp"));
        assert!(state.profiles.iter().any(|p| p.tls == TlsMode::Reality));

        // All imported profile ids must be non-empty and unique.
        let ids: HashSet<&str> = state.profiles.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids.len(), state.profiles.len());
        assert!(state.profiles.iter().all(|p| p.id.starts_with('p')));
        assert!(state.profiles.iter().all(|p| {
            p.sub_id
                .as_ref()
                .is_some_and(|id| state.subscriptions.iter().any(|s| &s.id == id))
        }));

        // Persist/load into a temp dir (never next to the real DB).
        let tmp = temp_dir("live");
        save_state(&tmp, &state).unwrap();
        let loaded = load_state(&tmp);
        assert_eq!(loaded.profiles.len(), state.profiles.len());
        assert_eq!(loaded.subscriptions.len(), state.subscriptions.len());

        // Pool of all sing-box-supported profiles must validate.
        let supported: Vec<Profile> = state
            .profiles
            .iter()
            .filter(|p| sing_box_supported(p).is_ok())
            .cloned()
            .collect();
        let unsupported = state.profiles.len() - supported.len();
        let xray_required = state
            .profiles
            .iter()
            .filter(|p| crate::config::xray_required(p))
            .count();
        let connectable = state.profiles.iter().filter(|p| is_connectable(p)).count();
        println!(
            "live v2rayN: sing-box supported={} unsupported={} xray_required={} not_connectable={}",
            supported.len(),
            unsupported,
            xray_required,
            state.profiles.len() - connectable
        );
        assert!(!supported.is_empty());
        let pool = build_singbox_pool(
            &supported,
            &PoolOptions {
                mixed_port: 22808,
                api_port: 22809,
                active_tag: None,
                bypass_lan: true,
            },
        )
        .unwrap();
        let mut by_reason: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        for p in state
            .profiles
            .iter()
            .filter(|p| sing_box_supported(p).is_err())
        {
            // Aggregate unsupported reasons only; no endpoints/credentials.
            let reason = sing_box_supported(p).unwrap_err();
            let key = reason.split(':').next().unwrap_or("other").to_string();
            *by_reason.entry(key).or_default() += 1;
        }
        println!("live v2rayN: unsupported reasons={by_reason:?}");
        if let Some(bin) = find_core("sing_box/sing-box") {
            let cfg_path = tmp.join("pool.json");
            std::fs::write(&cfg_path, serde_json::to_vec_pretty(&pool).unwrap()).unwrap();
            let out = Command::new(&bin)
                .args(["check", "-c"])
                .arg(&cfg_path)
                .output()
                .expect("run sing-box check");
            if !out.status.success() {
                // Do not print config (contains real endpoints); only the core error lines.
                let stderr = String::from_utf8_lossy(&out.stderr);
                let tail: Vec<&str> = stderr.lines().rev().take(6).collect();
                panic!("sing-box check failed for real pool: {}", tail.join(" | "));
            }
            println!(
                "live v2rayN: sing-box pool check OK ({} nodes)",
                supported.len()
            );
        } else {
            println!("live v2rayN: sing-box binary not found, skipped pool check");
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    #[ignore = "live: fetches up to 3 real subscription URLs and prints aggregate counts only"]
    fn live_fetch_sample_subscriptions() {
        let Some(db) = v2rayn_default_path() else {
            eprintln!("live: v2rayN database not found, skipping");
            return;
        };
        let conn = match open_readonly(&db) {
            Ok(c) => c,
            Err(_) => return,
        };
        let mut urls: Vec<String> = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT Url FROM SubItem WHERE Url IS NOT NULL AND TRIM(Url) != '' ORDER BY Sort LIMIT 3",
        )
            && let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) {
                for u in rows.flatten() {
                    urls.push(u);
                }
            }
        println!("live subscriptions: fetching {} URLs", urls.len());
        let mut total_ok = 0usize;
        let mut total_fail = 0usize;
        let mut total_profiles = 0usize;
        let mut by_proto: std::collections::BTreeMap<&'static str, usize> =
            std::collections::BTreeMap::new();
        let mut errs: std::collections::BTreeMap<&'static str, usize> =
            std::collections::BTreeMap::new();
        let mut fetched = 0usize;
        let mut fetch_errors: std::collections::BTreeMap<&'static str, usize> =
            std::collections::BTreeMap::new();
        for url in &urls {
            let resp = match fetch_subscription(url, "v2rayN/7.25.6") {
                Ok(r) => {
                    fetched += 1;
                    r
                }
                Err(e) => {
                    let kind = match &e {
                        SubError::InvalidUrl(_) => "InvalidUrl",
                        SubError::Request(_) => "Request",
                        SubError::HttpStatus(_) => "HttpStatus",
                        SubError::TooLarge(_) => "TooLarge",
                        SubError::UnsupportedFormat(_) => "UnsupportedFormat",
                        SubError::InvalidHeaders(_) => "InvalidHeaders",
                        SubError::Convert(_) => "Convert",
                    };
                    *fetch_errors.entry(kind).or_default() += 1;
                    continue;
                }
            };
            let parsed = parse_subscription_body(&resp);
            total_profiles += parsed.len();
            for item in parsed {
                match item {
                    Ok(p) => {
                        total_ok += 1;
                        *by_proto.entry(p.protocol.label()).or_default() += 1;
                    }
                    Err(e) => {
                        total_fail += 1;
                        *errs.entry(err_kind(&e)).or_default() += 1;
                    }
                }
            }
        }
        println!(
            "live subscriptions: fetched={fetched}/{} fetch_errors={fetch_errors:?} parsed_ok={total_ok} parse_errors={total_fail} total_entries={total_profiles}",
            urls.len()
        );
        println!("live subscriptions: protocols={by_proto:?} error_kinds={errs:?}");
        assert_eq!(urls.len(), fetched + fetch_errors.values().sum::<usize>());
        if urls.is_empty() {
            eprintln!("live: no remote subscription URLs in database, skipping");
        }
    }
}
