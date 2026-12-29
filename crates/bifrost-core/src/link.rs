//! Share-link parsing for all schemes Bifrost understands.
//!
//! The parser is deliberately self-contained (manual authority/query splitting
//! instead of relying on `url` for non-special schemes) so that links with raw
//! base64 userinfo or missing padding still parse, and malformed input always
//! produces a `LinkError` instead of a panic.

use crate::model::{Profile, Protocol, TlsMode, now_unix};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use percent_encoding::percent_decode_str;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LinkError {
    #[error("empty link")]
    Empty,
    #[error("unsupported link scheme: {0}")]
    UnsupportedScheme(String),
    #[error("invalid link syntax: {0}")]
    InvalidSyntax(String),
    #[error("invalid base64: {0}")]
    InvalidBase64(String),
    #[error("invalid JSON: {0}")]
    InvalidJson(String),
    #[error("missing required field: {0}")]
    MissingField(&'static str),
    #[error("invalid port: {0}")]
    InvalidPort(String),
    #[error("invalid value for {field}: {detail}")]
    InvalidValue { field: &'static str, detail: String },
    #[error("unsupported format: {0}")]
    UnsupportedFormat(String),
}

/// Percent-decode using UTF-8 lossy conversion. `+` is kept literal so base64
/// values in query strings survive.
pub(crate) fn pct_decode(s: &str) -> String {
    percent_decode_str(s).decode_utf8_lossy().into_owned()
}

/// Decode base64 in standard or URL-safe alphabets, padded or unpadded,
/// ignoring whitespace.
pub(crate) fn decode_base64_bytes(input: &str) -> Option<Vec<u8>> {
    let cleaned: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    let trimmed = cleaned.trim_end_matches('=');
    if trimmed.is_empty() {
        return if cleaned.is_empty() {
            None
        } else {
            Some(Vec::new())
        };
    }
    for engine in [&STANDARD_NO_PAD, &URL_SAFE_NO_PAD] {
        if let Ok(bytes) = engine.decode(trimmed) {
            return Some(bytes);
        }
    }
    None
}

pub(crate) fn decode_base64_string(input: &str) -> Option<String> {
    let bytes = decode_base64_bytes(input)?;
    String::from_utf8(bytes).ok()
}

fn parse_bool_str(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

pub(crate) fn normalize_network(net: &str) -> String {
    match net.trim().to_ascii_lowercase().as_str() {
        "" | "raw" | "tcp" => "tcp".to_string(),
        "h2" => "http".to_string(),
        "splithttp" => "xhttp".to_string(),
        other => other.to_string(),
    }
}

pub(crate) fn normalize_header_type(v: &str) -> Option<String> {
    let t = v.trim().to_ascii_lowercase();
    if t.is_empty() || t == "none" {
        None
    } else {
        Some(t)
    }
}

pub(crate) fn split_alpn(s: &str) -> Vec<String> {
    s.split(',')
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

pub(crate) fn leading_u32(s: &str) -> Option<u32> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    if let Ok(v) = t.parse::<u32>() {
        return Some(v);
    }
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

pub(crate) fn parse_u16_text(s: &str, allow_zero: bool) -> Result<u16, LinkError> {
    let t = s.trim();
    if t.is_empty() {
        return Err(LinkError::InvalidPort("empty".to_string()));
    }
    if !t.chars().all(|c| c.is_ascii_digit()) {
        return Err(LinkError::InvalidPort(t.to_string()));
    }
    let n: u32 = t
        .parse()
        .map_err(|_| LinkError::InvalidPort(t.to_string()))?;
    if n > 65535 || (!allow_zero && n == 0) {
        return Err(LinkError::InvalidPort(t.to_string()));
    }
    Ok(n as u16)
}

fn require_port(port: Option<u16>) -> Result<u16, LinkError> {
    match port {
        None => Err(LinkError::MissingField("port")),
        Some(0) => Err(LinkError::InvalidPort("0".to_string())),
        Some(p) => Ok(p),
    }
}

#[derive(Debug, Clone, Default)]
struct Params {
    map: HashMap<String, String>,
}

impl Params {
    fn parse(q: Option<&str>) -> Self {
        let mut map = HashMap::new();
        if let Some(q) = q {
            for pair in q.split('&') {
                if pair.is_empty() {
                    continue;
                }
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                let key = pct_decode(k).trim().to_ascii_lowercase();
                if key.is_empty() {
                    continue;
                }
                map.insert(key, pct_decode(v));
            }
        }
        Self { map }
    }

    fn get(&self, keys: &[&str]) -> Option<&str> {
        for key in keys {
            if let Some(v) = self.map.get(*key)
                && !v.is_empty()
            {
                return Some(v.as_str());
            }
        }
        None
    }

    fn get_trimmed(&self, keys: &[&str]) -> Option<String> {
        self.get(keys)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    fn get_bool(&self, keys: &[&str]) -> Option<bool> {
        self.get(keys).map(parse_bool_str)
    }

    fn get_u32(&self, keys: &[&str]) -> Option<u32> {
        self.get(keys).and_then(leading_u32)
    }
}

#[derive(Debug, Clone)]
struct ParsedUrl {
    scheme: String,
    userinfo: Option<String>,
    host: String,
    port: Option<u16>,
    query: Params,
    fragment: Option<String>,
}

fn scheme_rest(raw: &str) -> Result<(String, &str), LinkError> {
    let (scheme, rest) = raw
        .split_once("://")
        .ok_or_else(|| LinkError::InvalidSyntax("missing '://' separator".to_string()))?;
    let scheme = scheme.trim().to_ascii_lowercase();
    if scheme.is_empty() {
        return Err(LinkError::InvalidSyntax("empty scheme".to_string()));
    }
    Ok((scheme, rest))
}

fn split_fragment(s: &str) -> (&str, Option<String>) {
    match s.find('#') {
        Some(i) => (&s[..i], Some(pct_decode(&s[i + 1..]))),
        None => (s, None),
    }
}

/// Split `host[:port]` (or `[v6]:port`) into host and optional port.
fn split_host_port(hostport: &str) -> Result<(String, Option<u16>), LinkError> {
    let hp = hostport.trim();
    if hp.is_empty() {
        return Err(LinkError::MissingField("host"));
    }
    if let Some(rest) = hp.strip_prefix('[') {
        let end = rest
            .find(']')
            .ok_or_else(|| LinkError::InvalidSyntax("unclosed IPv6 bracket".to_string()))?;
        let host = &rest[..end];
        let after = &rest[end + 1..];
        let port = if after.is_empty() {
            None
        } else if let Some(p) = after.strip_prefix(':') {
            Some(parse_u16_text(p, false)?)
        } else {
            return Err(LinkError::InvalidSyntax(
                "unexpected characters after IPv6 literal".to_string(),
            ));
        };
        let host = pct_decode(host).trim().to_string();
        if host.is_empty() {
            return Err(LinkError::MissingField("host"));
        }
        return Ok((host, port));
    }
    let colon_count = hp.chars().filter(|&c| c == ':').count();
    if colon_count == 0 {
        let host = pct_decode(hp).trim().to_string();
        if host.is_empty() {
            return Err(LinkError::MissingField("host"));
        }
        return Ok((host, None));
    }
    if colon_count == 1 {
        let (host, port) = hp.rsplit_once(':').unwrap();
        let host = pct_decode(host).trim().to_string();
        if host.is_empty() {
            return Err(LinkError::MissingField("host"));
        }
        return Ok((host, Some(parse_u16_text(port, false)?)));
    }
    // Unbracketed IPv6 literal without a port. Requiring brackets for v6:port
    // avoids mangling addresses whose last hextet is numeric.
    let host = pct_decode(hp).trim().to_string();
    if host.is_empty() {
        return Err(LinkError::MissingField("host"));
    }
    Ok((host, None))
}

impl ParsedUrl {
    fn parse(raw: &str) -> Result<Self, LinkError> {
        let (scheme, rest) = scheme_rest(raw)?;
        let (before_frag, fragment) = split_fragment(rest);
        let (before_q, q) = match before_frag.find('?') {
            Some(i) => (&before_frag[..i], Some(&before_frag[i + 1..])),
            None => (before_frag, None),
        };

        // A path slash can only appear after the authority; raw base64 in
        // userinfo may legitimately contain '/', so search after the last '@'.
        let at = before_q.rfind('@');
        let path_search_from = at.map(|i| i + 1).unwrap_or(0);
        let slash = before_q[path_search_from..]
            .find('/')
            .map(|i| i + path_search_from);
        let authority = &before_q[..slash.unwrap_or(before_q.len())];

        let (userinfo_raw, hostport) = match authority.rfind('@') {
            Some(i) => (Some(&authority[..i]), &authority[i + 1..]),
            None => (None, authority),
        };
        let (host, port) = split_host_port(hostport)?;
        let userinfo = userinfo_raw.map(pct_decode).filter(|u| !u.is_empty());

        Ok(Self {
            scheme,
            userinfo,
            host,
            port,
            query: Params::parse(q),
            fragment: fragment.filter(|f| !f.trim().is_empty()),
        })
    }
}

fn pick_remarks(fragment: Option<String>, specific: Option<String>) -> Option<String> {
    let clean = |s: String| {
        let t = s.trim();
        if t.is_empty() {
            None
        } else {
            Some(t.to_string())
        }
    };
    fragment
        .and_then(clean)
        .or_else(|| specific.and_then(clean))
}

fn finalize(mut profile: Profile, raw: &str, remarks: Option<String>) -> Profile {
    let remarks = remarks.and_then(|s| {
        let t = s.trim();
        if t.is_empty() {
            None
        } else {
            Some(t.to_string())
        }
    });
    profile.remarks = remarks.unwrap_or_else(|| {
        if !profile.address.trim().is_empty() && profile.port != 0 {
            profile.endpoint()
        } else {
            profile.protocol.label().to_string()
        }
    });
    profile.raw_link = Some(raw.trim().to_string());
    if profile.added_at == 0 {
        profile.added_at = now_unix();
    }
    profile.assign_id();
    profile
}

fn parse_tls_value(v: &str) -> Option<TlsMode> {
    match v.trim().to_ascii_lowercase().as_str() {
        "tls" | "xtls" => Some(TlsMode::Tls),
        "reality" => Some(TlsMode::Reality),
        "none" | "" => Some(TlsMode::None),
        _ => None,
    }
}

fn apply_stream_params(
    p: &mut Profile,
    params: &Params,
    default_network: &str,
    default_tls: TlsMode,
) {
    let network = params
        .get(&["type", "net", "network"])
        .map(normalize_network)
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| normalize_network(default_network));
    p.network = network.clone();

    if let Some(ht) = params
        .get(&["headertype", "header_type", "header"])
        .and_then(normalize_header_type)
    {
        p.header_type = Some(ht);
    }

    if let Some(host) = params.get_trimmed(&["host"]) {
        p.host = Some(host);
    }
    if let Some(path) = params.get_trimmed(&["path"]) {
        p.path = Some(path);
    }
    if let Some(sn) = params.get_trimmed(&["servicename", "service_name", "service"]) {
        p.service_name = Some(sn);
    }
    if p.service_name.is_none()
        && p.network == "grpc"
        && let Some(path) = p.path.clone()
    {
        p.service_name = Some(path);
    }
    if let Some(mode) = params.get_trimmed(&["mode"]) {
        p.mode = Some(mode.to_ascii_lowercase());
    }
    if let Some(flow) = params.get_trimmed(&["flow"]) {
        p.flow = Some(flow);
    }

    p.tls = params
        .get(&["security", "tls"])
        .and_then(parse_tls_value)
        .unwrap_or(default_tls);

    if let Some(sni) = params.get_trimmed(&["sni", "peer", "servername", "server_name"]) {
        p.sni = Some(sni);
    }
    if let Some(alpn) = params.get(&["alpn"]) {
        let list = split_alpn(alpn);
        if !list.is_empty() {
            p.alpn = list;
        }
    }
    if let Some(fp) = params.get_trimmed(&["fp", "fingerprint"]) {
        p.fingerprint = Some(fp);
    }
    if let Some(ua) = params.get_trimmed(&["ua", "useragent", "user_agent"]) {
        p.user_agent = Some(ua);
    }
    if let Some(v) = params.get_bool(&["allowinsecure", "allow_insecure", "insecure"]) {
        p.allow_insecure = v;
    }
    if let Some(v) = params.get_trimmed(&["pbk", "publickey", "public_key"]) {
        p.public_key = Some(v);
    }
    if let Some(v) = params.get_trimmed(&["sid", "shortid", "short_id"]) {
        p.short_id = Some(v);
    }
    if let Some(v) = params.get_trimmed(&["spx", "spiderx", "spider_x"]) {
        p.spider_x = Some(v);
    }
    if let Some(v) = params.get_trimmed(&["mldsa65verify", "mldsa65_verify", "pqv"]) {
        p.mldsa65_verify = Some(v);
    }
    if let Some(v) = params.get_trimmed(&["ech", "echconfiglist", "ech_config_list"]) {
        p.ech_config_list = Some(v);
    }
    if let Some(v) = params.get_trimmed(&["extra", "xhttpextra", "xhttp_extra"]) {
        p.xhttp_extra = Some(v);
    }
}

/// Parse a single share link.
pub fn parse_link(input: &str) -> Result<Profile, LinkError> {
    let raw = input.trim().trim_start_matches('\u{feff}').trim();
    if raw.is_empty() {
        return Err(LinkError::Empty);
    }
    let (scheme, rest) = scheme_rest(raw)?;
    match scheme.as_str() {
        "vmess" => parse_vmess(raw, rest),
        "vless" => parse_vless(raw, rest),
        "trojan" => parse_trojan(raw, rest),
        "ss" => parse_ss(raw, rest),
        "ssr" => parse_ssr(raw, rest),
        "hysteria2" | "hy2" => parse_hysteria2(raw),
        "hysteria" => parse_hysteria(raw),
        "tuic" => parse_tuic(raw),
        "wireguard" | "wg" => parse_wireguard(raw),
        "anytls" => parse_anytls(raw, rest),
        "socks" | "socks5" | "socks5h" => parse_socks(raw, rest),
        "http" | "https" => parse_http_proxy(raw, rest),
        "naive+https" | "naive+quic" => parse_naive(raw, rest),
        "masque" => parse_masque(raw, rest),
        other => Err(LinkError::UnsupportedScheme(other.to_string())),
    }
}

/// Parse a newline-separated list of links. Blank lines and `#`/`//` comments
/// are ignored; every other line yields a `Result`.
pub fn parse_links(text: &str) -> Vec<Result<Profile, LinkError>> {
    let mut out = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace());
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        out.push(parse_link(line));
    }
    out
}

// ---------------------------------------------------------------------------
// vmess

fn json_get<'a>(obj: &'a serde_json::Value, keys: &[&str]) -> Option<&'a serde_json::Value> {
    for key in keys {
        if let Some(v) = obj.get(*key)
            && !v.is_null()
        {
            return Some(v);
        }
    }
    None
}

fn json_to_string(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                Some(t.to_string())
            }
        }
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn json_str(obj: &serde_json::Value, keys: &[&str]) -> Option<String> {
    json_get(obj, keys).and_then(json_to_string)
}

fn json_bool(obj: &serde_json::Value, keys: &[&str]) -> Option<bool> {
    let v = json_get(obj, keys)?;
    match v {
        serde_json::Value::Bool(b) => Some(*b),
        serde_json::Value::Number(n) => Some(n.as_i64().unwrap_or(0) != 0),
        serde_json::Value::String(s) => Some(parse_bool_str(s)),
        _ => None,
    }
}

fn json_alpn(obj: &serde_json::Value) -> Vec<String> {
    match json_get(obj, &["alpn"]) {
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        Some(serde_json::Value::String(s)) => split_alpn(s),
        _ => Vec::new(),
    }
}

fn parse_vmess(raw: &str, rest: &str) -> Result<Profile, LinkError> {
    let (body, frag) = split_fragment(rest);
    let body = body.trim();
    if body.is_empty() {
        return Err(LinkError::Empty);
    }

    let looks_like_uri = body.split('?').next().unwrap_or(body).contains('@');

    if looks_like_uri {
        let parsed = ParsedUrl::parse(raw)?;
        let port = require_port(parsed.port)?;
        let uuid = parsed
            .userinfo
            .clone()
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
            .ok_or(LinkError::MissingField("uuid"))?;
        let mut p = Profile {
            protocol: Protocol::Vmess,
            address: parsed.host.clone(),
            port,
            uuid: Some(uuid),
            ..Profile::default()
        };
        let cipher = parsed
            .query
            .get_trimmed(&["encryption", "scy"])
            .unwrap_or_else(|| "auto".to_string());
        p.encryption = Some(cipher);
        if let Some(aid) = parsed.query.get(&["alterid", "aid"]) {
            p.alter_id = aid.trim().parse::<u16>().unwrap_or(0);
        }
        apply_stream_params(&mut p, &parsed.query, "tcp", TlsMode::None);
        return Ok(finalize(p, raw, frag));
    }

    // Base64 JSON form.
    let b64 = body.split('?').next().unwrap_or(body);
    let decoded = decode_base64_string(b64)
        .or_else(|| decode_base64_string(&pct_decode(b64)))
        .ok_or_else(|| LinkError::InvalidBase64("vmess payload is not base64".to_string()))?;
    let json: serde_json::Value =
        serde_json::from_str(decoded.trim()).map_err(|e| LinkError::InvalidJson(e.to_string()))?;
    if !json.is_object() {
        return Err(LinkError::InvalidJson(
            "vmess payload must be a JSON object".to_string(),
        ));
    }

    let address = json_str(&json, &["add", "address"]).ok_or(LinkError::MissingField("address"))?;
    let port = match json_get(&json, &["port"]) {
        None => return Err(LinkError::MissingField("port")),
        Some(serde_json::Value::Number(n)) => {
            let raw_num = n.to_string();
            parse_u16_text(&raw_num, false)?
        }
        Some(serde_json::Value::String(s)) => {
            if s.trim().is_empty() {
                return Err(LinkError::MissingField("port"));
            }
            parse_u16_text(s, false)?
        }
        Some(_) => return Err(LinkError::InvalidPort("non-scalar".to_string())),
    };
    let uuid = json_str(&json, &["id", "uuid"]).ok_or(LinkError::MissingField("uuid"))?;

    let mut p = Profile {
        protocol: Protocol::Vmess,
        address,
        port,
        uuid: Some(uuid),
        ..Profile::default()
    };

    let raw_security = json_str(&json, &["security"]);
    let tls_raw = json_str(&json, &["tls"]).or_else(|| {
        raw_security
            .clone()
            .filter(|s| matches!(s.to_ascii_lowercase().as_str(), "tls" | "reality"))
    });
    if let Some(tls) = tls_raw {
        p.tls = parse_tls_value(&tls).unwrap_or(TlsMode::None);
    }
    let cipher = json_str(&json, &["scy", "cipher"])
        .or_else(|| {
            raw_security
                .clone()
                .filter(|s| !matches!(s.to_ascii_lowercase().as_str(), "tls" | "reality"))
        })
        .unwrap_or_else(|| "auto".to_string());
    p.encryption = Some(cipher);
    if let Some(aid) = json_str(&json, &["aid", "alterId", "alter_id"]) {
        p.alter_id = aid.trim().parse::<u16>().unwrap_or(0);
    }
    p.network = normalize_network(
        &json_str(&json, &["net", "network"]).unwrap_or_else(|| "tcp".to_string()),
    );
    p.header_type =
        json_str(&json, &["type", "headerType"]).and_then(|v| normalize_header_type(&v));
    p.host = json_str(&json, &["host"]).map(|v| pct_decode(&v));
    p.path = json_str(&json, &["path"]).map(|v| pct_decode(&v));
    p.service_name = json_str(&json, &["serviceName", "service_name", "service"]);
    if p.service_name.is_none() && p.network == "grpc" {
        p.service_name = p.path.clone();
    }
    p.mode = json_str(&json, &["mode"]).map(|v| v.to_ascii_lowercase());
    p.flow = json_str(&json, &["flow"]);
    p.sni = json_str(&json, &["sni", "servername", "peer"]).map(|v| pct_decode(&v));
    p.alpn = json_alpn(&json);
    p.fingerprint = json_str(&json, &["fp", "fingerprint"]);
    if let Some(v) = json_bool(&json, &["allowInsecure", "allow_insecure", "insecure"]) {
        p.allow_insecure = v;
    }
    p.public_key = json_str(&json, &["pbk", "publicKey", "public_key"]);
    p.short_id = json_str(&json, &["sid", "shortId", "short_id"]);
    p.spider_x = json_str(&json, &["spx", "spiderX", "spider_x"]).map(|v| pct_decode(&v));
    p.mldsa65_verify = json_str(&json, &["mldsa65Verify", "mldsa65_verify", "pqv"]);
    p.ech_config_list = json_str(&json, &["ech", "echConfigList", "ech_config_list"]);
    if let Some(extra) = json_get(&json, &["extra", "xhttpExtra", "xhttp_extra"]) {
        p.xhttp_extra = match extra {
            serde_json::Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
            serde_json::Value::Object(_) => Some(extra.to_string()),
            _ => None,
        };
    }
    let remarks = json_str(&json, &["ps", "remarks", "name"]);
    Ok(finalize(p, raw, pick_remarks(frag, remarks)))
}

// ---------------------------------------------------------------------------
// vless / trojan / anytls / socks / http / naive

fn parse_vless(raw: &str, _rest: &str) -> Result<Profile, LinkError> {
    let parsed = ParsedUrl::parse(raw)?;
    let port = require_port(parsed.port)?;
    let uuid = parsed
        .userinfo
        .clone()
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
        .ok_or(LinkError::MissingField("uuid"))?;
    let mut p = Profile {
        protocol: Protocol::Vless,
        address: parsed.host.clone(),
        port,
        uuid: Some(uuid),
        ..Profile::default()
    };
    let encryption = parsed
        .query
        .get_trimmed(&["encryption"])
        .unwrap_or_else(|| "none".to_string());
    p.encryption = Some(encryption);
    apply_stream_params(&mut p, &parsed.query, "tcp", TlsMode::None);
    Ok(finalize(p, raw, parsed.fragment))
}

fn parse_trojan(raw: &str, _rest: &str) -> Result<Profile, LinkError> {
    let parsed = ParsedUrl::parse(raw)?;
    let port = require_port(parsed.port)?;
    let password = parsed
        .userinfo
        .clone()
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
        .ok_or(LinkError::MissingField("password"))?;
    let mut p = Profile {
        protocol: Protocol::Trojan,
        address: parsed.host.clone(),
        port,
        password: Some(password),
        ..Profile::default()
    };
    apply_stream_params(&mut p, &parsed.query, "tcp", TlsMode::None);
    Ok(finalize(p, raw, parsed.fragment))
}

fn parse_anytls(raw: &str, _rest: &str) -> Result<Profile, LinkError> {
    let parsed = ParsedUrl::parse(raw)?;
    let port = require_port(parsed.port)?;
    let password = parsed
        .userinfo
        .clone()
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
        .ok_or(LinkError::MissingField("password"))?;
    let mut p = Profile {
        protocol: Protocol::AnyTls,
        address: parsed.host.clone(),
        port,
        password: Some(password),
        tls: TlsMode::Tls,
        network: "tcp".to_string(),
        ..Profile::default()
    };
    apply_stream_params(&mut p, &parsed.query, "tcp", TlsMode::Tls);
    p.tls = TlsMode::Tls;
    Ok(finalize(p, raw, parsed.fragment))
}

fn split_user_pass(userinfo: &str) -> (Option<String>, Option<String>) {
    let decoded = pct_decode(userinfo);
    let decoded = decoded.trim();
    if decoded.is_empty() {
        return (None, None);
    }
    match decoded.split_once(':') {
        Some((u, p)) => {
            let u = u.trim();
            (
                if u.is_empty() {
                    None
                } else {
                    Some(u.to_string())
                },
                if p.is_empty() {
                    None
                } else {
                    Some(p.to_string())
                },
            )
        }
        None => (Some(decoded.to_string()), None),
    }
}

fn parse_socks(raw: &str, _rest: &str) -> Result<Profile, LinkError> {
    let parsed = ParsedUrl::parse(raw)?;
    let port = require_port(parsed.port)?;
    let mut username = None;
    let mut password = None;
    if let Some(userinfo) = parsed.userinfo.as_deref() {
        let decoded = pct_decode(userinfo);
        let decoded = decoded.trim();
        if !decoded.is_empty() {
            if decoded.contains(':') {
                let (u, p) = split_user_pass(decoded);
                username = u;
                password = p;
            } else if let Some(inner) = decode_base64_string(decoded) {
                let inner = inner.trim();
                if inner.contains(':') {
                    let (u, p) = split_user_pass(inner);
                    username = u;
                    password = p;
                } else if !inner.is_empty() {
                    username = Some(inner.to_string());
                }
            } else {
                username = Some(decoded.to_string());
            }
        }
    }
    let p = Profile {
        protocol: Protocol::Socks,
        address: parsed.host.clone(),
        port,
        username,
        password,
        network: "tcp".to_string(),
        ..Profile::default()
    };
    Ok(finalize(p, raw, parsed.fragment))
}

fn parse_http_proxy(raw: &str, _rest: &str) -> Result<Profile, LinkError> {
    let parsed = ParsedUrl::parse(raw)?;
    if parsed.port.is_none() {
        return Err(LinkError::MissingField("port"));
    }
    let port = require_port(parsed.port)?;
    let (username, password) = parsed
        .userinfo
        .as_deref()
        .map(split_user_pass)
        .unwrap_or((None, None));
    let mut p = Profile {
        protocol: Protocol::Http,
        address: parsed.host.clone(),
        port,
        username,
        password,
        network: "tcp".to_string(),
        tls: if parsed.scheme == "https" {
            TlsMode::Tls
        } else {
            TlsMode::None
        },
        ..Profile::default()
    };
    if let Some(sni) = parsed.query.get_trimmed(&["sni", "servername", "peer"]) {
        p.sni = Some(sni);
    }
    if let Some(v) = parsed
        .query
        .get_bool(&["allowinsecure", "allow_insecure", "insecure"])
    {
        p.allow_insecure = v;
    }
    if let Some(fp) = parsed.query.get_trimmed(&["fp", "fingerprint"]) {
        p.fingerprint = Some(fp);
    }
    if let Some(alpn) = parsed.query.get(&["alpn"]) {
        p.alpn = split_alpn(alpn);
    }
    Ok(finalize(p, raw, parsed.fragment))
}

fn parse_naive(raw: &str, _rest: &str) -> Result<Profile, LinkError> {
    let parsed = ParsedUrl::parse(raw)?;
    let port = match parsed.port {
        Some(0) => return Err(LinkError::InvalidPort("0".to_string())),
        Some(p) => p,
        None => 443,
    };
    let userinfo = parsed
        .userinfo
        .clone()
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
        .ok_or(LinkError::MissingField("username"))?;
    let (u, p) = userinfo
        .split_once(':')
        .ok_or(LinkError::MissingField("password"))?;
    let username = u.trim();
    if username.is_empty() {
        return Err(LinkError::MissingField("username"));
    }
    if p.is_empty() {
        return Err(LinkError::MissingField("password"));
    }
    let mut profile = Profile {
        protocol: Protocol::Naive,
        address: parsed.host.clone(),
        port,
        username: Some(username.to_string()),
        password: Some(p.to_string()),
        tls: TlsMode::Tls,
        network: if parsed.scheme == "naive+quic" {
            "quic".to_string()
        } else {
            "tcp".to_string()
        },
        ..Profile::default()
    };
    if let Some(sni) = parsed.query.get_trimmed(&["sni", "servername", "peer"]) {
        profile.sni = Some(sni);
    }
    if let Some(v) = parsed
        .query
        .get_bool(&["allowinsecure", "allow_insecure", "insecure"])
    {
        profile.allow_insecure = v;
    }
    if let Some(fp) = parsed.query.get_trimmed(&["fp", "fingerprint"]) {
        profile.fingerprint = Some(fp);
    }
    if let Some(alpn) = parsed.query.get(&["alpn"]) {
        profile.alpn = split_alpn(alpn);
    }
    Ok(finalize(profile, raw, parsed.fragment))
}

/// Parse `masque://[user[:pass]@]host[:port]?...` links. Port defaults to 443
/// and transport is always QUIC over TLS. Credentials are optional so token /
/// unauthenticated endpoint URIs can be represented too.
fn parse_masque(raw: &str, _rest: &str) -> Result<Profile, LinkError> {
    let parsed = ParsedUrl::parse(raw)?;
    let port = match parsed.port {
        Some(0) => return Err(LinkError::InvalidPort("0".to_string())),
        Some(p) => p,
        None => 443,
    };
    let (mut username, mut password) = parsed
        .userinfo
        .as_deref()
        .map(split_user_pass)
        .unwrap_or((None, None));
    if password.is_none() {
        password = parsed
            .query
            .get_trimmed(&["password", "pass", "token"])
            .or(password);
    }
    if username.is_none() {
        username = parsed
            .query
            .get_trimmed(&["username", "user", "uuid", "id"])
            .or(username);
    }
    let mut profile = Profile {
        protocol: Protocol::Masque,
        address: parsed.host.clone(),
        port,
        username,
        password,
        tls: TlsMode::Tls,
        network: "quic".to_string(),
        ..Profile::default()
    };
    if let Some(sni) = parsed.query.get_trimmed(&["sni", "servername", "server_name", "peer"]) {
        profile.sni = Some(sni);
    }
    if let Some(v) = parsed
        .query
        .get_bool(&["allowinsecure", "allow_insecure", "insecure"])
    {
        profile.allow_insecure = v;
    }
    if let Some(fp) = parsed.query.get_trimmed(&["fp", "fingerprint"]) {
        profile.fingerprint = Some(fp);
    }
    if let Some(alpn) = parsed.query.get(&["alpn"]) {
        profile.alpn = split_alpn(alpn);
    }
    Ok(finalize(profile, raw, parsed.fragment))
}

// ---------------------------------------------------------------------------
// shadowsocks / ssr

fn parse_ss_plugin(query: &Params) -> Result<(Option<String>, Option<String>), LinkError> {
    let Some(raw) = query.get(&["plugin"]) else {
        return Ok((None, None));
    };
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok((None, None));
    }
    let (name, opts) = match raw.split_once(';') {
        Some((n, o)) => (n.trim(), o.trim()),
        None => (raw, ""),
    };
    if name.is_empty() {
        return Err(LinkError::InvalidValue {
            field: "plugin",
            detail: "empty plugin name".to_string(),
        });
    }
    let opts = if opts.is_empty() {
        None
    } else {
        Some(opts.to_string())
    };
    Ok((Some(name.to_string()), opts))
}

fn parse_ss_credentials(userinfo: &str) -> Result<(String, String), LinkError> {
    let decoded = pct_decode(userinfo);
    let decoded = decoded.trim();
    if decoded.is_empty() {
        return Err(LinkError::MissingField("method"));
    }
    let creds = if decoded.contains(':') {
        decoded.to_string()
    } else {
        decode_base64_string(decoded)
            .ok_or_else(|| LinkError::InvalidBase64("shadowsocks userinfo".to_string()))?
    };
    let (method, password) = creds
        .split_once(':')
        .ok_or_else(|| LinkError::InvalidSyntax("shadowsocks credentials need ':'".to_string()))?;
    let method = method.trim().to_ascii_lowercase();
    if method.is_empty() {
        return Err(LinkError::MissingField("method"));
    }
    let password = password.trim();
    if password.is_empty() {
        return Err(LinkError::MissingField("password"));
    }
    Ok((method, password.to_string()))
}

fn parse_ss(raw: &str, rest: &str) -> Result<Profile, LinkError> {
    let (before_frag, frag) = split_fragment(rest);
    let (body, q) = match before_frag.find('?') {
        Some(i) => (&before_frag[..i], Some(&before_frag[i + 1..])),
        None => (before_frag, None),
    };
    let body = body.trim();
    if body.is_empty() {
        return Err(LinkError::Empty);
    }
    let query = Params::parse(q);
    let (plugin, plugin_opts) = parse_ss_plugin(&query)?;

    if let Some(at) = body.rfind('@') {
        // SIP002: userinfo@host:port[/path]?plugin=...
        let userinfo = &body[..at];
        let hostpart = &body[at + 1..];
        let hostpart = hostpart.split('/').next().unwrap_or(hostpart);
        let (host, port_opt) = split_host_port(hostpart)?;
        let port = require_port(port_opt)?;
        let (method, password) = parse_ss_credentials(userinfo)?;
        let p = Profile {
            protocol: Protocol::Shadowsocks,
            address: host,
            port,
            method: Some(method),
            password: Some(password),
            plugin,
            plugin_opts,
            network: "tcp".to_string(),
            ..Profile::default()
        };
        Ok(finalize(p, raw, frag))
    } else {
        // Legacy: base64(method:password@host:port)
        let decoded = decode_base64_string(body)
            .filter(|s| s.contains('@') && s.contains(':'))
            .or_else(|| {
                decode_base64_string(body.trim_end_matches('/')).filter(|s| s.contains('@'))
            })
            .ok_or_else(|| {
                LinkError::InvalidBase64("shadowsocks legacy link payload".to_string())
            })?;
        let decoded = decoded.trim();
        let at = decoded.rfind('@').ok_or_else(|| {
            LinkError::InvalidSyntax("shadowsocks payload missing '@'".to_string())
        })?;
        let creds = &decoded[..at];
        let hostpart = decoded[at + 1..].trim().trim_end_matches('/');
        let (host, port_opt) = split_host_port(hostpart)?;
        let port = require_port(port_opt)?;
        let (method_raw, password_raw) = creds
            .split_once(':')
            .ok_or(LinkError::MissingField("method"))?;
        let method = method_raw.trim().to_ascii_lowercase();
        if method.is_empty() {
            return Err(LinkError::MissingField("method"));
        }
        let password = password_raw.trim();
        if password.is_empty() {
            return Err(LinkError::MissingField("password"));
        }
        let p = Profile {
            protocol: Protocol::Shadowsocks,
            address: host,
            port,
            method: Some(method),
            password: Some(password.to_string()),
            plugin,
            plugin_opts,
            network: "tcp".to_string(),
            ..Profile::default()
        };
        Ok(finalize(p, raw, frag))
    }
}

fn decode_ssr_param(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(decoded) = decode_base64_string(t) {
        let decoded = decoded.trim();
        if !decoded.is_empty() && !decoded.chars().any(|c| c.is_control()) {
            return Some(decoded.to_string());
        }
    }
    Some(t.to_string())
}

fn parse_ssr(raw: &str, rest: &str) -> Result<Profile, LinkError> {
    let (body, frag) = split_fragment(rest);
    let body = body.trim();
    if body.is_empty() {
        return Err(LinkError::Empty);
    }
    let decoded = decode_base64_string(body)
        .or_else(|| decode_base64_string(&pct_decode(body)))
        .ok_or_else(|| LinkError::InvalidBase64("ssr payload is not base64".to_string()))?;
    let decoded = decoded.trim();
    let (main, q) = match decoded.find('?') {
        Some(i) => (&decoded[..i], Some(&decoded[i + 1..])),
        None => (decoded, None),
    };
    let main = main.trim().trim_end_matches('/');
    let parts: Vec<&str> = main.rsplitn(6, ':').collect();
    if parts.len() != 6 {
        return Err(LinkError::InvalidSyntax(
            "ssr payload needs host:port:protocol:method:obfs:password".to_string(),
        ));
    }
    let pass_b64 = parts[0].trim();
    let obfs = parts[1].trim();
    let method = parts[2].trim();
    let ssr_protocol = parts[3].trim();
    let port_str = parts[4].trim();
    let host = parts[5].trim();
    if host.is_empty() {
        return Err(LinkError::MissingField("host"));
    }
    if port_str.is_empty() {
        return Err(LinkError::MissingField("port"));
    }
    let port = parse_u16_text(port_str, false)?;
    if method.is_empty() {
        return Err(LinkError::MissingField("method"));
    }
    if obfs.is_empty() {
        return Err(LinkError::MissingField("obfs"));
    }
    if ssr_protocol.is_empty() {
        return Err(LinkError::MissingField("protocol"));
    }
    let password = decode_base64_string(pass_b64)
        .filter(|s| !s.is_empty())
        .ok_or(LinkError::MissingField("password"))?;
    let query = Params::parse(q);
    let remarks_param = query.get(&["remarks"]).and_then(decode_ssr_param);
    let obfs_param = query.get(&["obfsparam"]).and_then(decode_ssr_param);
    let proto_param = query.get(&["protoparam"]).and_then(decode_ssr_param);
    let p = Profile {
        protocol: Protocol::ShadowsocksR,
        address: pct_decode(host),
        port,
        method: Some(method.to_ascii_lowercase()),
        password: Some(password),
        ssr_protocol: Some(ssr_protocol.to_string()),
        ssr_protocol_param: proto_param,
        ssr_obfs: Some(obfs.to_string()),
        ssr_obfs_param: obfs_param,
        network: "tcp".to_string(),
        ..Profile::default()
    };
    Ok(finalize(p, raw, pick_remarks(frag, remarks_param)))
}

// ---------------------------------------------------------------------------
// hysteria / hysteria2 / tuic

fn parse_hysteria2(raw: &str) -> Result<Profile, LinkError> {
    let parsed = ParsedUrl::parse(raw)?;
    let port = require_port(parsed.port)?;
    let password = parsed
        .userinfo
        .clone()
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
        .or_else(|| parsed.query.get_trimmed(&["auth"]))
        .ok_or(LinkError::MissingField("password"))?;
    let mut p = Profile {
        protocol: Protocol::Hysteria2,
        address: parsed.host.clone(),
        port,
        password: Some(password),
        tls: TlsMode::Tls,
        network: "quic".to_string(),
        ..Profile::default()
    };
    if let Some(sni) = parsed.query.get_trimmed(&["sni", "peer", "servername"]) {
        p.sni = Some(sni);
    }
    if let Some(v) = parsed
        .query
        .get_bool(&["insecure", "allowinsecure", "allow_insecure"])
    {
        p.allow_insecure = v;
    }
    if let Some(alpn) = parsed.query.get(&["alpn"]) {
        p.alpn = split_alpn(alpn);
    }
    if let Some(fp) = parsed.query.get_trimmed(&["fp", "fingerprint"]) {
        p.fingerprint = Some(fp);
    }
    if let Some(obfs) = parsed.query.get_trimmed(&["obfs"]) {
        p.obfs = Some(obfs.to_ascii_lowercase());
    }
    if let Some(pw) = parsed
        .query
        .get_trimmed(&["obfs-password", "obfspassword", "obfs_password"])
    {
        p.obfs_password = Some(pw);
    }
    if let Some(v) = parsed.query.get_u32(&["up", "upmbps", "up_mbps"]) {
        p.up_mbps = Some(v);
    }
    if let Some(v) = parsed.query.get_u32(&["down", "downmbps", "down_mbps"]) {
        p.down_mbps = Some(v);
    }
    if let Some(ports) = parsed.query.get_trimmed(&["ports", "mport"]) {
        p.ports = Some(ports);
    }
    if let Some(v) = parsed.query.get_trimmed(&["ech", "echconfiglist"]) {
        p.ech_config_list = Some(v);
    }
    Ok(finalize(p, raw, parsed.fragment))
}

fn parse_hysteria(raw: &str) -> Result<Profile, LinkError> {
    let parsed = ParsedUrl::parse(raw)?;
    let port = require_port(parsed.port)?;
    let password = parsed
        .query
        .get_trimmed(&["auth", "auth_str", "authstr"])
        .or_else(|| {
            parsed
                .userinfo
                .clone()
                .map(|u| u.trim().to_string())
                .filter(|u| !u.is_empty())
        })
        .ok_or(LinkError::MissingField("password"))?;
    let mut p = Profile {
        protocol: Protocol::Hysteria,
        address: parsed.host.clone(),
        port,
        password: Some(password),
        tls: TlsMode::Tls,
        network: "quic".to_string(),
        ..Profile::default()
    };
    if let Some(sni) = parsed.query.get_trimmed(&["peer", "sni", "servername"]) {
        p.sni = Some(sni);
    }
    if let Some(v) = parsed
        .query
        .get_bool(&["insecure", "allowinsecure", "allow_insecure"])
    {
        p.allow_insecure = v;
    }
    if let Some(alpn) = parsed.query.get(&["alpn"]) {
        p.alpn = split_alpn(alpn);
    }
    if let Some(obfs) = parsed.query.get_trimmed(&["obfs"]) {
        p.obfs = Some(obfs);
    }
    if let Some(v) =
        parsed
            .query
            .get_trimmed(&["obfsparam", "obfs-param", "obfspassword", "obfs_password"])
    {
        p.obfs_password = Some(v);
    }
    if let Some(mode) = parsed.query.get_trimmed(&["protocol", "mode"]) {
        p.mode = Some(mode.to_ascii_lowercase());
    }
    if let Some(v) = parsed.query.get_u32(&["upmbps", "up", "up_mbps"]) {
        p.up_mbps = Some(v);
    }
    if let Some(v) = parsed.query.get_u32(&["downmbps", "down", "down_mbps"]) {
        p.down_mbps = Some(v);
    }
    Ok(finalize(p, raw, parsed.fragment))
}

fn parse_tuic(raw: &str) -> Result<Profile, LinkError> {
    let parsed = ParsedUrl::parse(raw)?;
    let port = require_port(parsed.port)?;
    let (uuid, mut password) = match parsed.userinfo.as_deref() {
        Some(u) => match u.split_once(':') {
            Some((id, pw)) => (id.trim().to_string(), Some(pw.to_string())),
            None => (u.trim().to_string(), None),
        },
        None => (String::new(), None),
    };
    if uuid.is_empty() {
        return Err(LinkError::MissingField("uuid"));
    }
    if password
        .as_deref()
        .map(|s| s.trim().is_empty())
        .unwrap_or(true)
    {
        password = parsed.query.get_trimmed(&["password", "passwd", "pwd"]);
    }
    let password = password
        .filter(|s| !s.trim().is_empty())
        .ok_or(LinkError::MissingField("password"))?;
    let mut p = Profile {
        protocol: Protocol::Tuic,
        address: parsed.host.clone(),
        port,
        uuid: Some(uuid),
        password: Some(password),
        tls: TlsMode::Tls,
        network: "quic".to_string(),
        ..Profile::default()
    };
    if let Some(sni) = parsed.query.get_trimmed(&["sni", "peer", "servername"]) {
        p.sni = Some(sni);
    }
    if let Some(v) = parsed
        .query
        .get_bool(&["allow_insecure", "allowinsecure", "insecure"])
    {
        p.allow_insecure = v;
    }
    if let Some(alpn) = parsed.query.get(&["alpn"]) {
        p.alpn = split_alpn(alpn);
    }
    if let Some(fp) = parsed.query.get_trimmed(&["fp", "fingerprint"]) {
        p.fingerprint = Some(fp);
    }
    if let Some(v) = parsed.query.get_trimmed(&[
        "congestion_control",
        "congestion-control",
        "congestioncontrol",
    ]) {
        p.congestion_control = Some(v.to_ascii_lowercase());
    }
    if let Some(v) = parsed
        .query
        .get_trimmed(&["udp_relay_mode", "udp-relay-mode", "udprelaymode"])
    {
        p.udp_relay_mode = Some(v.to_ascii_lowercase());
    }
    Ok(finalize(p, raw, parsed.fragment))
}

// ---------------------------------------------------------------------------
// wireguard

pub(crate) fn normalize_cidr(addr: &str) -> String {
    let a = addr.trim();
    if a.contains('/') {
        a.to_string()
    } else if a.contains(':') {
        format!("{a}/128")
    } else {
        format!("{a}/32")
    }
}

pub(crate) fn parse_reserved(value: &str) -> Result<Vec<u8>, LinkError> {
    let t = value.trim();
    if t.is_empty() {
        return Ok(Vec::new());
    }
    let decimal_list = t
        .split([',', ' ', '\t'])
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>();
    if !decimal_list.is_empty()
        && decimal_list
            .iter()
            .all(|s| s.trim().chars().all(|c| c.is_ascii_digit()))
        && (t.contains(',') || t.contains(' ') || t.chars().all(|c| c.is_ascii_digit()))
    {
        let mut out = Vec::new();
        for part in decimal_list {
            let n: u16 = part.trim().parse().map_err(|_| LinkError::InvalidValue {
                field: "reserved",
                detail: "invalid byte".to_string(),
            })?;
            if n > 255 {
                return Err(LinkError::InvalidValue {
                    field: "reserved",
                    detail: "byte out of range".to_string(),
                });
            }
            out.push(n as u8);
        }
        return Ok(out);
    }
    let hex = t.strip_prefix("0x").unwrap_or(t);
    if hex.len() >= 6 && hex.len().is_multiple_of(2) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        let mut out = Vec::new();
        for i in (0..hex.len()).step_by(2) {
            let b =
                u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| LinkError::InvalidValue {
                    field: "reserved",
                    detail: "invalid hex".to_string(),
                })?;
            out.push(b);
        }
        return Ok(out);
    }
    if let Some(bytes) = decode_base64_bytes(t)
        && !bytes.is_empty()
    {
        return Ok(bytes);
    }
    Err(LinkError::InvalidValue {
        field: "reserved",
        detail: "expected decimal list, hex or base64".to_string(),
    })
}

fn parse_wireguard(raw: &str) -> Result<Profile, LinkError> {
    let parsed = ParsedUrl::parse(raw)?;
    let port = require_port(parsed.port)?;
    let query = &parsed.query;

    let (mut private_key, mut peer_from_userinfo) = match parsed.userinfo.as_deref() {
        Some(u) => match u.split_once(':') {
            Some((a, b)) => (a.trim().to_string(), Some(b.trim().to_string())),
            None => (u.trim().to_string(), None),
        },
        None => (String::new(), None),
    };
    if private_key.is_empty() {
        private_key = query
            .get_trimmed(&["privatekey", "private_key", "privkey", "key"])
            .unwrap_or_default();
    }
    if private_key.is_empty() {
        return Err(LinkError::MissingField("private_key"));
    }
    let peer_public_key = query
        .get_trimmed(&[
            "publickey",
            "public_key",
            "peer_public_key",
            "peerpublickey",
            "pubkey",
        ])
        .or_else(|| peer_from_userinfo.take().filter(|s| !s.is_empty()))
        .ok_or(LinkError::MissingField("peer_public_key"))?;
    let preshared_key = query.get_trimmed(&["presharedkey", "preshared_key", "psk"]);

    let local_address: Vec<String> = query
        .get(&[
            "address",
            "addresses",
            "local_address",
            "localaddress",
            "ip",
        ])
        .map(|v| {
            v.split(',')
                .map(normalize_cidr)
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if local_address.is_empty() {
        return Err(LinkError::MissingField("local_address"));
    }

    let reserved = match query.get(&["reserved"]) {
        Some(v) => parse_reserved(v)?,
        None => Vec::new(),
    };
    let mtu = query.get_u32(&["mtu"]).filter(|v| *v > 0);
    let dns: Vec<String> = query
        .get(&["dns"])
        .map(|v| {
            v.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let p = Profile {
        protocol: Protocol::WireGuard,
        address: parsed.host.clone(),
        port,
        private_key: Some(private_key),
        peer_public_key: Some(peer_public_key),
        preshared_key,
        local_address,
        reserved,
        mtu,
        dns,
        network: "udp".to_string(),
        ..Profile::default()
    };
    Ok(finalize(p, raw, parsed.fragment))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_PBK: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

    fn ok(link: &str) -> Profile {
        parse_link(link).unwrap_or_else(|e| panic!("failed to parse {link}: {e}"))
    }

    fn err(link: &str) -> LinkError {
        parse_link(link).unwrap_err()
    }

    fn b64(s: &str) -> String {
        use base64::engine::general_purpose::STANDARD;
        STANDARD.encode(s)
    }

    fn b64_url(s: &str) -> String {
        use base64::engine::general_purpose::URL_SAFE;
        URL_SAFE.encode(s)
    }

    #[test]
    fn vmess_json_standard_and_urlsafe() {
        let json = serde_json::json!({
            "v": "2",
            "ps": "VMess WS",
            "add": "vmess.example.net",
            "port": "443",
            "id": "11111111-2222-3333-4444-555555555555",
            "aid": "0",
            "scy": "auto",
            "net": "ws",
            "type": "none",
            "host": "cdn.example.net",
            "path": "%2Fws%3Fed%3D2048",
            "tls": "tls",
            "sni": "cdn.example.net",
            "alpn": "h2,http/1.1",
            "fp": "chrome"
        })
        .to_string();
        for payload in [
            b64(&json),
            b64_url(&json),
            b64_url(&json).trim_end_matches('=').to_string(),
        ] {
            let p = ok(&format!("vmess://{payload}"));
            assert_eq!(p.protocol, Protocol::Vmess);
            assert_eq!(p.remarks, "VMess WS");
            assert_eq!(p.address, "vmess.example.net");
            assert_eq!(p.port, 443);
            assert_eq!(
                p.uuid.as_deref(),
                Some("11111111-2222-3333-4444-555555555555")
            );
            assert_eq!(p.encryption.as_deref(), Some("auto"));
            assert_eq!(p.network, "ws");
            assert_eq!(p.header_type, None);
            assert_eq!(p.host.as_deref(), Some("cdn.example.net"));
            assert_eq!(p.path.as_deref(), Some("/ws?ed=2048"));
            assert_eq!(p.tls, TlsMode::Tls);
            assert_eq!(p.sni.as_deref(), Some("cdn.example.net"));
            assert_eq!(p.alpn, vec!["h2", "http/1.1"]);
            assert_eq!(p.fingerprint.as_deref(), Some("chrome"));
            assert!(p.raw_link.as_deref().unwrap().starts_with("vmess://"));
            assert!(p.id.starts_with('p') && p.id.len() == 17);
        }
    }

    #[test]
    fn vmess_json_numeric_fields_and_grpc() {
        let json = r#"{"v":2,"ps":"num","add":"203.0.113.7","port":8443,"id":"11111111-2222-3333-4444-555555555555","aid":0,"net":"grpc","path":"svc","tls":"tls","sni":"grpc.example.net","allowInsecure":true,"alpn":["h2"]}"#;
        let p = ok(&format!("vmess://{}", b64(json)));
        assert_eq!(p.port, 8443);
        assert_eq!(p.network, "grpc");
        assert_eq!(p.service_name.as_deref(), Some("svc"));
        assert!(p.allow_insecure);
        assert_eq!(p.alpn, vec!["h2"]);
    }

    #[test]
    fn vmess_uri_form() {
        let p = ok(
            "vmess://11111111-2222-3333-4444-555555555555@vm.example.net:443?encryption=auto&security=tls&type=ws&host=cdn.example.net&path=%2Fws&sni=cdn.example.net&alpn=h2%2Chttp%2F1.1&fp=firefox&alterId=0#URI%20VMess",
        );
        assert_eq!(p.protocol, Protocol::Vmess);
        assert_eq!(p.remarks, "URI VMess");
        assert_eq!(p.address, "vm.example.net");
        assert_eq!(p.port, 443);
        assert_eq!(
            p.uuid.as_deref(),
            Some("11111111-2222-3333-4444-555555555555")
        );
        assert_eq!(p.encryption.as_deref(), Some("auto"));
        assert_eq!(p.tls, TlsMode::Tls);
        assert_eq!(p.network, "ws");
        assert_eq!(p.host.as_deref(), Some("cdn.example.net"));
        assert_eq!(p.path.as_deref(), Some("/ws"));
        assert_eq!(p.sni.as_deref(), Some("cdn.example.net"));
        assert_eq!(p.alpn, vec!["h2", "http/1.1"]);
        assert_eq!(p.fingerprint.as_deref(), Some("firefox"));
    }

    #[test]
    fn vless_reality_vision_full() {
        let link = format!(
            "vless://11111111-2222-3333-4444-555555555555@203.0.113.10:443?encryption=none&flow=xtls-rprx-vision&security=reality&sni=www.example.com&fp=chrome&pbk={TEST_PBK}&sid=0123abcd&spx=%2F&type=tcp&headerType=none&alpn=h2%2Chttp%2F1.1&allowInsecure=0&mldsa65Verify=deadbeef&ech=QUJD#Reality%20%F0%9F%94%92"
        );
        let p = ok(&link);
        assert_eq!(p.protocol, Protocol::Vless);
        assert_eq!(p.remarks, "Reality 🔒");
        assert_eq!(p.address, "203.0.113.10");
        assert_eq!(p.port, 443);
        assert_eq!(
            p.uuid.as_deref(),
            Some("11111111-2222-3333-4444-555555555555")
        );
        assert_eq!(p.flow.as_deref(), Some("xtls-rprx-vision"));
        assert_eq!(p.encryption.as_deref(), Some("none"));
        assert_eq!(p.network, "tcp");
        assert_eq!(p.header_type, None);
        assert_eq!(p.tls, TlsMode::Reality);
        assert_eq!(p.sni.as_deref(), Some("www.example.com"));
        assert_eq!(p.fingerprint.as_deref(), Some("chrome"));
        assert_eq!(p.public_key.as_deref(), Some(TEST_PBK));
        assert_eq!(p.short_id.as_deref(), Some("0123abcd"));
        assert_eq!(p.spider_x.as_deref(), Some("/"));
        assert_eq!(p.alpn, vec!["h2", "http/1.1"]);
        assert!(!p.allow_insecure);
        assert_eq!(p.mldsa65_verify.as_deref(), Some("deadbeef"));
        assert_eq!(p.ech_config_list.as_deref(), Some("QUJD"));
    }

    #[test]
    fn vless_ws_xhttp_httpupgrade_grpc() {
        let ws = ok(
            "vless://11111111-2222-3333-4444-555555555555@ws.example.net:443?type=ws&security=tls&sni=ws.example.net&host=cdn.example.net&path=%2Fchat&fp=firefox#WS",
        );
        assert_eq!(ws.network, "ws");
        assert_eq!(ws.tls, TlsMode::Tls);
        assert_eq!(ws.host.as_deref(), Some("cdn.example.net"));
        assert_eq!(ws.path.as_deref(), Some("/chat"));

        let xhttp = ok(
            "vless://11111111-2222-3333-4444-555555555555@xh.example.net:443?type=xhttp&security=reality&sni=xh.example.net&path=%2Fassignment&host=xh.example.net&mode=packet-up&extra=%7B%22xPaddingBytes%22%3A%22100-1000%22%7D&pbk=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA&sid=ab&fp=chrome#XHTTP",
        );
        assert_eq!(xhttp.network, "xhttp");
        assert_eq!(xhttp.tls, TlsMode::Reality);
        assert_eq!(xhttp.mode.as_deref(), Some("packet-up"));
        assert_eq!(xhttp.path.as_deref(), Some("/assignment"));
        assert_eq!(
            xhttp.xhttp_extra.as_deref(),
            Some("{\"xPaddingBytes\":\"100-1000\"}")
        );

        let hu = ok(
            "vless://11111111-2222-3333-4444-555555555555@hu.example.net:443?type=httpupgrade&security=tls&host=hu.example.net&path=%2Fupgrade#HU",
        );
        assert_eq!(hu.network, "httpupgrade");
        assert_eq!(hu.path.as_deref(), Some("/upgrade"));

        let grpc = ok(
            "vless://11111111-2222-3333-4444-555555555555@grpc.example.net:443?type=grpc&security=tls&serviceName=my-svc&mode=gun&sni=grpc.example.net&alpn=h2&fp=chrome#GRPC",
        );
        assert_eq!(grpc.network, "grpc");
        assert_eq!(grpc.service_name.as_deref(), Some("my-svc"));
        assert_eq!(grpc.mode.as_deref(), Some("gun"));
        assert_eq!(grpc.alpn, vec!["h2"]);

        let raw_tcp = ok(
            "vless://11111111-2222-3333-4444-555555555555@raw.example.net:80?type=raw&headerType=http&host=raw.example.net&path=%2Fx#Raw",
        );
        assert_eq!(raw_tcp.network, "tcp");
        assert_eq!(raw_tcp.header_type.as_deref(), Some("http"));
        assert_eq!(raw_tcp.tls, TlsMode::None);
    }

    #[test]
    fn vless_encryption_passthrough() {
        let p = ok(
            "vless://11111111-2222-3333-4444-555555555555@enc.example.net:443?encryption=mlkem768x25519plus.native.0rtt.AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA&security=reality&pbk=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA&sid=01&fp=chrome&type=tcp#MLKEM",
        );
        assert_eq!(
            p.encryption.as_deref(),
            Some("mlkem768x25519plus.native.0rtt.AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")
        );
        assert_eq!(p.tls, TlsMode::Reality);
    }

    #[test]
    fn trojan_links() {
        let p = ok(
            "trojan://s3cret%20pass@tr.example.net:443?security=tls&sni=tr.example.net&type=ws&host=cdn.example.net&path=%2Ftr&alpn=h2%2Chttp%2F1.1&fp=chrome&allowInsecure=1#Trojan%20WS",
        );
        assert_eq!(p.protocol, Protocol::Trojan);
        assert_eq!(p.remarks, "Trojan WS");
        assert_eq!(p.password.as_deref(), Some("s3cret pass"));
        assert_eq!(p.tls, TlsMode::Tls);
        assert_eq!(p.network, "ws");
        assert_eq!(p.host.as_deref(), Some("cdn.example.net"));
        assert_eq!(p.path.as_deref(), Some("/tr"));
        assert_eq!(p.sni.as_deref(), Some("tr.example.net"));
        assert!(p.allow_insecure);

        // no fragment -> remarks = address:port
        let bare = ok("trojan://secret@203.0.113.20:443?security=tls&sni=example.net");
        assert_eq!(bare.remarks, "203.0.113.20:443");
    }

    #[test]
    fn shadowsocks_sip002_and_plugins() {
        let userinfo = b64_url("aes-256-gcm:correct horse");
        let link = format!(
            "ss://{userinfo}@ss.example.net:8388/?plugin=obfs-local%3Bobfs%3Dhttp%3Bobfs-host%3Dcdn.example.net#SS%20Obfs"
        );
        let p = ok(&link);
        assert_eq!(p.protocol, Protocol::Shadowsocks);
        assert_eq!(p.remarks, "SS Obfs");
        assert_eq!(p.address, "ss.example.net");
        assert_eq!(p.port, 8388);
        assert_eq!(p.method.as_deref(), Some("aes-256-gcm"));
        assert_eq!(p.password.as_deref(), Some("correct horse"));
        assert_eq!(p.plugin.as_deref(), Some("obfs-local"));
        assert_eq!(
            p.plugin_opts.as_deref(),
            Some("obfs=http;obfs-host=cdn.example.net")
        );
        assert_eq!(p.tls, TlsMode::None);

        let plain = format!(
            "ss://{}@2022.example.net:443#2022",
            b64_url("2022-blake3-aes-128-gcm:key/with+chars==")
        );
        let p = ok(&plain);
        assert_eq!(p.method.as_deref(), Some("2022-blake3-aes-128-gcm"));
        assert_eq!(p.password.as_deref(), Some("key/with+chars=="));

        let plain_userinfo = ok("ss://chacha20-ietf-poly1305:pass%40word@s.example.net:8388#Plain");
        assert_eq!(
            plain_userinfo.method.as_deref(),
            Some("chacha20-ietf-poly1305")
        );
        assert_eq!(plain_userinfo.password.as_deref(), Some("pass@word"));

        let v2p = ok(
            "ss://YWVzLTEyOC1nY206cGFzcw@v2p.example.net:443/?plugin=v2ray-plugin%3Btls%3Bhost%3Dcdn.example.net#V2P",
        );
        assert_eq!(v2p.plugin.as_deref(), Some("v2ray-plugin"));
        assert_eq!(v2p.plugin_opts.as_deref(), Some("tls;host=cdn.example.net"));
    }

    #[test]
    fn shadowsocks_legacy_base64() {
        let legacy = b64("chacha20-ietf-poly1305:p@ss:word@legacy.example.net:8388");
        let p = ok(&format!("ss://{legacy}#Legacy"));
        assert_eq!(p.protocol, Protocol::Shadowsocks);
        assert_eq!(p.remarks, "Legacy");
        assert_eq!(p.address, "legacy.example.net");
        assert_eq!(p.port, 8388);
        assert_eq!(p.method.as_deref(), Some("chacha20-ietf-poly1305"));
        assert_eq!(p.password.as_deref(), Some("p@ss:word"));
    }

    #[test]
    fn ssr_base64_urlsafe() {
        let main = format!(
            "ssr.example.net:443:auth_aes128_md5:aes-256-cfb:tls1.2_ticket_auth:{}",
            b64_url("ssr password")
        );
        let q = format!(
            "obfsparam={}&protoparam={}&remarks={}&group={}",
            b64_url("obfs.example.net"),
            b64_url("42:abc"),
            b64_url("SSR Node"),
            b64_url("My Group")
        );
        let payload = b64_url(&format!("{main}/?{q}"));
        let p = ok(&format!("ssr://{payload}"));
        assert_eq!(p.protocol, Protocol::ShadowsocksR);
        assert_eq!(p.remarks, "SSR Node");
        assert_eq!(p.address, "ssr.example.net");
        assert_eq!(p.port, 443);
        assert_eq!(p.password.as_deref(), Some("ssr password"));
        assert_eq!(p.method.as_deref(), Some("aes-256-cfb"));
        assert_eq!(p.ssr_protocol.as_deref(), Some("auth_aes128_md5"));
        assert_eq!(p.ssr_protocol_param.as_deref(), Some("42:abc"));
        assert_eq!(p.ssr_obfs.as_deref(), Some("tls1.2_ticket_auth"));
        assert_eq!(p.ssr_obfs_param.as_deref(), Some("obfs.example.net"));
    }

    #[test]
    fn hysteria2_hy2_with_obfs_and_hopping() {
        for scheme in ["hysteria2", "hy2"] {
            let link = format!(
                "{scheme}://hy2%20pass@203.0.113.30:443?sni=hy2.example.net&insecure=1&obfs=salamander&obfs-password=obfs%20secret&alpn=h3&up=50&down=200&mport=20000-30000&fp=chrome#Hy2%20Node"
            );
            let p = ok(&link);
            assert_eq!(p.protocol, Protocol::Hysteria2);
            assert_eq!(p.remarks, "Hy2 Node");
            assert_eq!(p.password.as_deref(), Some("hy2 pass"));
            assert_eq!(p.tls, TlsMode::Tls);
            assert_eq!(p.network, "quic");
            assert_eq!(p.sni.as_deref(), Some("hy2.example.net"));
            assert!(p.allow_insecure);
            assert_eq!(p.obfs.as_deref(), Some("salamander"));
            assert_eq!(p.obfs_password.as_deref(), Some("obfs secret"));
            assert_eq!(p.alpn, vec!["h3"]);
            assert_eq!(p.up_mbps, Some(50));
            assert_eq!(p.down_mbps, Some(200));
            assert_eq!(p.ports.as_deref(), Some("20000-30000"));
            assert_eq!(p.fingerprint.as_deref(), Some("chrome"));
        }
    }

    #[test]
    fn hysteria_v1() {
        let p = ok(
            "hysteria://hy.example.net:443?auth=v1%20auth&peer=hy.example.net&insecure=1&upmbps=100&downmbps=50&alpn=hysteria&obfs=xplus&obfsParam=obfsp&protocol=udp#Hy1",
        );
        assert_eq!(p.protocol, Protocol::Hysteria);
        assert_eq!(p.remarks, "Hy1");
        assert_eq!(p.password.as_deref(), Some("v1 auth"));
        assert_eq!(p.tls, TlsMode::Tls);
        assert_eq!(p.sni.as_deref(), Some("hy.example.net"));
        assert!(p.allow_insecure);
        assert_eq!(p.up_mbps, Some(100));
        assert_eq!(p.down_mbps, Some(50));
        assert_eq!(p.alpn, vec!["hysteria"]);
        assert_eq!(p.obfs.as_deref(), Some("xplus"));
        assert_eq!(p.obfs_password.as_deref(), Some("obfsp"));
        assert_eq!(p.mode.as_deref(), Some("udp"));
    }

    #[test]
    fn tuic_userinfo_and_query_password() {
        let a = ok(
            "tuic://11111111-2222-3333-4444-555555555555:tuic%3Apass@tuic.example.net:443?congestion_control=bbr&udp_relay_mode=native&alpn=h3&sni=tuic.example.net&allow_insecure=1#TUIC",
        );
        assert_eq!(a.protocol, Protocol::Tuic);
        assert_eq!(a.remarks, "TUIC");
        assert_eq!(
            a.uuid.as_deref(),
            Some("11111111-2222-3333-4444-555555555555")
        );
        assert_eq!(a.password.as_deref(), Some("tuic:pass"));
        assert_eq!(a.congestion_control.as_deref(), Some("bbr"));
        assert_eq!(a.udp_relay_mode.as_deref(), Some("native"));
        assert_eq!(a.tls, TlsMode::Tls);
        assert_eq!(a.network, "quic");
        assert_eq!(a.alpn, vec!["h3"]);
        assert!(a.allow_insecure);

        let b = ok(
            "tuic://11111111-2222-3333-4444-555555555555@tuic2.example.net:443?password=query%20secret&sni=tuic2.example.net#Query",
        );
        assert_eq!(
            b.uuid.as_deref(),
            Some("11111111-2222-3333-4444-555555555555")
        );
        assert_eq!(b.password.as_deref(), Some("query secret"));
    }

    #[test]
    fn wireguard_schemes() {
        let std_key = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        let link = format!(
            "wireguard://{std_key}@wg.example.net:51820?publickey={std_key}&presharedkey={std_key}&address=172.16.0.2%2F32%2Cfd00%3A%3A2%2F128&mtu=1420&reserved=1%2C2%2C3&dns=1.1.1.1%2C2606%3A4700%3A4700%3A%3A1111#WG%20Node"
        );
        let p = ok(&link);
        assert_eq!(p.protocol, Protocol::WireGuard);
        assert_eq!(p.remarks, "WG Node");
        assert_eq!(p.address, "wg.example.net");
        assert_eq!(p.port, 51820);
        assert_eq!(p.private_key.as_deref(), Some(std_key));
        assert_eq!(p.peer_public_key.as_deref(), Some(std_key));
        assert_eq!(p.preshared_key.as_deref(), Some(std_key));
        assert_eq!(p.local_address, vec!["172.16.0.2/32", "fd00::2/128"]);
        assert_eq!(p.mtu, Some(1420));
        assert_eq!(p.reserved, vec![1, 2, 3]);
        assert_eq!(p.dns, vec!["1.1.1.1", "2606:4700:4700::1111"]);

        let wg = ok(&format!(
            "wg://{std_key}@wg2.example.net:51820?publicKey={std_key}&address=10.0.0.2&reserved=AQID#WG2"
        ));
        assert_eq!(wg.protocol, Protocol::WireGuard);
        assert_eq!(wg.local_address, vec!["10.0.0.2/32"]);
        assert_eq!(wg.reserved, vec![1, 2, 3]);
        assert_eq!(wg.preshared_key, None);

        // raw base64 with '/' in private key must not be split as a path
        let raw_key = "ab/cd+ef/ghijklmnopqrstuvwxyz0123456789ABCD=";
        let slash = ok(&format!(
            "wireguard://{raw_key}@wg3.example.net:51820?publickey={std_key}&address=10.0.0.3/32#Slash"
        ));
        assert_eq!(slash.private_key.as_deref(), Some(raw_key));
    }

    #[test]
    fn anytls_socks_http_naive() {
        let any = ok(
            "anytls://secret@any.example.net:443?sni=any.example.net&fp=chrome&alpn=h2%2Chttp%2F1.1&insecure=1#AnyTLS",
        );
        assert_eq!(any.protocol, Protocol::AnyTls);
        assert_eq!(any.remarks, "AnyTLS");
        assert_eq!(any.password.as_deref(), Some("secret"));
        assert_eq!(any.tls, TlsMode::Tls);
        assert_eq!(any.sni.as_deref(), Some("any.example.net"));
        assert_eq!(any.alpn, vec!["h2", "http/1.1"]);
        assert!(any.allow_insecure);

        let socks_plain = ok("socks5://user:pass@203.0.113.40:1080#SOCKS");
        assert_eq!(socks_plain.protocol, Protocol::Socks);
        assert_eq!(socks_plain.username.as_deref(), Some("user"));
        assert_eq!(socks_plain.password.as_deref(), Some("pass"));
        assert_eq!(socks_plain.remarks, "SOCKS");

        let socks_b64 = ok(&format!(
            "socks://{}@203.0.113.41:1080#SOCKS%20B64",
            b64("user2:pass2")
        ));
        assert_eq!(socks_b64.username.as_deref(), Some("user2"));
        assert_eq!(socks_b64.password.as_deref(), Some("pass2"));

        let socks_noauth = ok("socks://203.0.113.42:1080");
        assert_eq!(socks_noauth.remarks, "203.0.113.42:1080");
        assert_eq!(socks_noauth.username, None);
        assert_eq!(socks_noauth.password, None);

        let http = ok("http://user:p%40ss@proxy.example.net:8080#HTTP");
        assert_eq!(http.protocol, Protocol::Http);
        assert_eq!(http.username.as_deref(), Some("user"));
        assert_eq!(http.password.as_deref(), Some("p@ss"));
        assert_eq!(http.port, 8080);
        assert_eq!(http.tls, TlsMode::None);

        let https = ok("https://proxy.example.net:443#HTTPS");
        assert_eq!(https.tls, TlsMode::Tls);
        assert_eq!(https.username, None);

        let naive = ok("naive+https://user:pass@naive.example.net:443?sni=naive.example.net#Naive");
        assert_eq!(naive.protocol, Protocol::Naive);
        assert_eq!(naive.username.as_deref(), Some("user"));
        assert_eq!(naive.password.as_deref(), Some("pass"));
        assert_eq!(naive.tls, TlsMode::Tls);
        assert_eq!(naive.network, "tcp");

        let naive_quic = ok("naive+quic://user:pass@naive2.example.net:443#NaiveQUIC");
        assert_eq!(naive_quic.network, "quic");
        assert_eq!(naive_quic.tls, TlsMode::Tls);

        let masque = ok(
            "masque://user:pass@masque.example.net:443?sni=masque.example.net&alpn=h2&insecure=1#MASQUE",
        );
        assert_eq!(masque.protocol, Protocol::Masque);
        assert_eq!(masque.address, "masque.example.net");
        assert_eq!(masque.port, 443);
        assert_eq!(masque.username.as_deref(), Some("user"));
        assert_eq!(masque.password.as_deref(), Some("pass"));
        assert_eq!(masque.tls, TlsMode::Tls);
        assert_eq!(masque.network, "quic");
        assert_eq!(masque.sni.as_deref(), Some("masque.example.net"));
        assert_eq!(masque.alpn, vec!["h2"]);
        assert!(masque.allow_insecure);
        let masque_default_port = ok("masque://masque2.example.net#M2");
        assert_eq!(masque_default_port.port, 443);
        assert_eq!(masque_default_port.username, None);
        let masque_token = ok("masque://masque3.example.net?token=abc#M3");
        assert_eq!(masque_token.password.as_deref(), Some("abc"));
    }

    #[test]
    fn ipv6_and_default_remarks() {
        let p = ok(
            "vless://11111111-2222-3333-4444-555555555555@[2001:db8::1]:443?security=tls&sni=example.net#",
        );
        assert_eq!(p.address, "2001:db8::1");
        assert_eq!(p.port, 443);
        assert_eq!(p.remarks, "[2001:db8::1]:443");
        assert_eq!(p.endpoint(), "[2001:db8::1]:443");
    }

    #[test]
    fn missing_credentials_are_errors() {
        assert_eq!(
            err("vless://@example.net:443"),
            LinkError::MissingField("uuid")
        );
        assert_eq!(
            err("vless://example.net:443"),
            LinkError::MissingField("uuid")
        );
        assert_eq!(
            err("trojan://@example.net:443"),
            LinkError::MissingField("password")
        );
        assert_eq!(
            err("hysteria2://@example.net:443"),
            LinkError::MissingField("password")
        );
        assert_eq!(
            err("tuic://11111111-2222-3333-4444-555555555555@example.net:443"),
            LinkError::MissingField("password")
        );
        assert_eq!(
            err("tuic://@example.net:443?password=x"),
            LinkError::MissingField("uuid")
        );
        assert_eq!(
            err("anytls://@example.net:443"),
            LinkError::MissingField("password")
        );
        assert_eq!(
            err("wireguard://@wg.example.net:51820?publickey=abc&address=10.0.0.1/32"),
            LinkError::MissingField("private_key")
        );
        assert_eq!(
            err("wireguard://priv@wg.example.net:51820?address=10.0.0.1/32"),
            LinkError::MissingField("peer_public_key")
        );
        assert_eq!(err("http://example.net"), LinkError::MissingField("port"));
        assert_eq!(err("https://example.net"), LinkError::MissingField("port"));
        assert!(matches!(
            err("ss://example.net:8388"),
            LinkError::InvalidBase64(_) | LinkError::InvalidSyntax(_)
        ));
        assert!(matches!(
            err("ssr://not-base64!!!"),
            LinkError::InvalidBase64(_)
        ));
    }

    #[test]
    fn malformed_inputs_never_panic() {
        let weird = [
            "",
            "   ",
            "://",
            "vless://",
            "vless://@",
            "vless://@:",
            "vless://id@:443",
            "vless://id@host:",
            "vless://id@host:abc",
            "vless://id@host:99999",
            "vless://id@host:0",
            "vless://id@[::1",
            "vless://id@[::1]:bogus",
            "vless://id@host:443?type=ws&path=%ZZ&security=reality&pbk=@@@",
            "vmess://",
            "vmess://!!!!",
            "vmess://eyJub3QiOiJqc29u",
            "vmess://@@@@",
            "ss://",
            "ss://@",
            "ss://%%%%@host:1",
            "ss://@host:8388",
            "ssr://",
            "ssr://AAAA",
            "hysteria2://pass@",
            "hysteria2://pass@host:0",
            "hysteria://host:443",
            "tuic://:@host:443",
            "wireguard://k@host:1?publickey=p&address=&&&reserved=999,999,999",
            "wireguard://k@host:1?publickey=p&address=10.0.0.1/32&reserved=zzz!!!",
            "anytls://pass@host:443?alpn=",
            "socks://%00%01%02@host:1080",
            "http://[]:80",
            "https://:443",
            "naive+https://@host:443",
            "naive+quic://user@host",
            "unknown://whatever",
            "\u{feff}vless://11111111-2222-3333-4444-555555555555@host:443",
            "vless://id@host:443#%FF%FE%00",
            &"vless://".repeat(100),
            &format!("vmess://{}", "A".repeat(10_000)),
            &format!("ss://{}", "!".repeat(1000)),
        ];
        for item in weird {
            let _ = parse_link(item);
        }
        let batch = parse_links("\u{feff}# comment\n\n// another\nfoo://bar\n");
        assert_eq!(batch.len(), 1);
        assert!(batch[0].is_err());
    }

    #[test]
    fn parse_links_skips_blanks_comments_and_keeps_order() {
        let text = "\u{feff}\n# comment\n// comment\n\ntrojan://a@b.example:443?security=tls#One\nnot a link\nvless://11111111-2222-3333-4444-555555555555@c.example:443#Two\n";
        let parsed = parse_links(text);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].as_ref().unwrap().remarks, "One");
        assert!(parsed[1].is_err());
        assert_eq!(parsed[2].as_ref().unwrap().remarks, "Two");
    }

    #[test]
    fn ids_are_stable_across_sources() {
        let a = ok(
            "vless://11111111-2222-3333-4444-555555555555@example.net:443?security=tls&sni=example.net&type=ws&path=%2Fws#Name A",
        );
        let b = ok(
            "vless://11111111-2222-3333-4444-555555555555@example.net:443?security=tls&sni=example.net&type=ws&path=%2Fws#Name B",
        );
        assert_eq!(a.id, b.id);
        assert_eq!(a.dedupe_key(), b.dedupe_key());
        let c = ok(
            "vless://11111111-2222-3333-4444-555555555556@example.net:443?security=tls&sni=example.net&type=ws&path=%2Fws#Name A",
        );
        assert_ne!(a.id, c.id);
    }

    #[test]
    fn unknown_query_params_are_ignored() {
        let p = ok(
            "vless://11111111-2222-3333-4444-555555555555@example.net:443?security=tls&sni=example.net&foo=bar&utm_source=x&type=tcp#Unknown",
        );
        assert_eq!(p.protocol, Protocol::Vless);
        assert_eq!(p.sni.as_deref(), Some("example.net"));
    }
}
