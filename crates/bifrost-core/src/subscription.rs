//! Subscription fetching, header parsing and body decoding.
//!
//! Header helpers and body decoders are pure functions so they can be unit
//! tested without network access. `fetch_subscription` is the only impure
//! entry point.

use crate::link::{
    LinkError, decode_base64_bytes, decode_base64_string, leading_u32, normalize_cidr,
    normalize_network, parse_links, parse_reserved, parse_u16_text, pct_decode, split_alpn,
};
use crate::model::{
    Profile, Protocol, SubUsage, TlsMode, now_unix, parse_subscription_url_list,
};
use serde_json::{Map as JsonMap, Value as JsonValue};
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum SubError {
    #[error("invalid subscription URL: {0}")]
    InvalidUrl(String),
    #[error("subscription request failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error("unexpected HTTP status: {0}")]
    HttpStatus(u16),
    #[error("subscription response too large: {0} bytes")]
    TooLarge(usize),
    #[error("unsupported subscription format: {0}")]
    UnsupportedFormat(String),
    #[error("invalid subscription headers: {0}")]
    InvalidHeaders(String),
    #[error("subscription conversion failed: {0}")]
    Convert(String),
}

/// Conversion targets accepted from v2rayN `SubConvertTargets` plus sing-box.
pub const CONVERT_TARGETS: &[&str] = &["", "v2ray", "clash", "mixed", "ss", "singbox"];

/// Normalize a conversion target; empty means conversion is disabled.
pub fn normalize_convert_target(raw: &str) -> Result<String, String> {
    let key = raw.trim().to_ascii_lowercase().replace(['-', '_', ' '], "");
    match key.as_str() {
        "" => Ok(String::new()),
        "v2ray" | "v2rayn" | "v2rayng" => Ok("v2ray".to_string()),
        "clash" | "clashmeta" | "mihomo" => Ok("clash".to_string()),
        "mixed" => Ok("mixed".to_string()),
        "ss" | "shadowsocks" => Ok("ss".to_string()),
        "singbox" => Ok("singbox".to_string()),
        _ => Err(format!(
            "Unknown convert target “{}” (use v2ray, clash, mixed, ss, singbox or leave empty).",
            raw.trim()
        )),
    }
}

/// Validate the global conversion service URL template (empty is allowed = disabled).
pub fn validate_convert_service_url(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err("Conversion service URL cannot contain spaces.".to_string());
    }
    let probe = trimmed.replace("{0}", "http%3A%2F%2Fexample.invalid");
    let parsed = url::Url::parse(&probe)
        .map_err(|e| format!("Invalid conversion service URL: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err("Conversion service URL must be an http(s) URL with a host.".to_string());
    }
    Ok(())
}

/// Validate one subscription source URL.
pub fn validate_subscription_url(raw: &str) -> Result<(), String> {
    let parsed = url::Url::parse(raw.trim()).map_err(|e| e.to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err("only http(s) URLs with a host are supported".to_string());
    }
    Ok(())
}

/// Build the conversion-service request URL for `source_url`.
///
/// Supports v2rayN's `https://service/sub?url={0}` template (and a plain service URL
/// without a placeholder by appending `url=`), and appends `target=` unless the
/// template already includes one.
pub fn build_convert_url(
    service_url: &str,
    target: &str,
    source_url: &str,
) -> Result<String, SubError> {
    validate_subscription_url(source_url).map_err(SubError::InvalidUrl)?;
    let target = normalize_convert_target(target).map_err(SubError::Convert)?;
    let service = service_url.trim();
    if service.is_empty() {
        return Err(SubError::Convert(
            "No subscription conversion service URL is configured".to_string(),
        ));
    }
    validate_convert_service_url(service).map_err(SubError::Convert)?;
    let encode_param = |value: &str| -> String {
        url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
    };
    let encoded_source = encode_param(source_url.trim());
    let mut url = if service.contains("{0}") {
        service.replace("{0}", &encoded_source)
    } else if service.contains("url=") {
        service.to_string()
    } else {
        let sep = if service.contains('?') { '&' } else { '?' };
        format!("{service}{sep}url={encoded_source}")
    };
    if !target.is_empty() && !url.contains("target=") {
        let sep = if url.contains('?') { '&' } else { '?' };
        url.push(sep);
        url.push_str("target=");
        url.push_str(&encode_param(&target));
    }
    let parsed = url::Url::parse(&url).map_err(|e| SubError::Convert(e.to_string()))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(SubError::Convert(
            "conversion service URL must be an http(s) URL with a host".to_string(),
        ));
    }
    Ok(url)
}

/// Parse extra HTTP headers JSON (a JSON object of string/number/bool values).
/// Returns validated `(name, value)` pairs; empty input yields an empty list.
pub fn parse_extra_headers_json(raw: &str) -> Result<Vec<(String, String)>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let value: JsonValue = serde_json::from_str(trimmed)
        .map_err(|e| format!("invalid JSON: {e}"))?;
    let obj = value
        .as_object()
        .ok_or_else(|| "headers must be a JSON object like {\"X-Header\":\"value\"}".to_string())?;
    let mut out = Vec::new();
    for (name, val) in obj {
        let name = name.trim();
        if name.is_empty() {
            return Err("header name cannot be empty".to_string());
        }
        reqwest::header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| format!("invalid header name “{name}”"))?;
        let text = match val {
            JsonValue::String(s) => s.clone(),
            JsonValue::Number(n) => n.to_string(),
            JsonValue::Bool(b) => b.to_string(),
            JsonValue::Null => String::new(),
            _ => {
                return Err(format!(
                    "header “{name}” must be a string, number, boolean or null"
                ));
            }
        };
        reqwest::header::HeaderValue::from_str(&text)
            .map_err(|_| format!("invalid value for header “{name}”"))?;
        out.push((name.to_string(), text));
    }
    Ok(out)
}

/// Options for fetching a subscription: per-sub overrides, proxy and conversion.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubFetchOptions {
    /// Effective User-Agent (empty falls back to the default v2rayN string).
    pub user_agent: String,
    /// Extra headers JSON; values override the defaults (Accept/User-Agent).
    pub headers_json: String,
    /// Optional local HTTP proxy URL (`http://127.0.0.1:<mixed port>`).
    pub proxy_url: Option<String>,
    /// Global conversion service URL template; empty disables conversion.
    pub convert_url: String,
    /// Per-sub conversion target; empty disables conversion.
    pub convert_target: String,
}

/// Split and validate a URL list, returning the normalized URLs.
pub fn parse_and_validate_urls(text: &str) -> Result<Vec<String>, String> {
    let urls = parse_subscription_url_list(text);
    if urls.is_empty() {
        return Err("Enter at least one subscription URL.".to_string());
    }
    for u in &urls {
        validate_subscription_url(u).map_err(|e| format!("Invalid subscription URL “{u}”: {e}"))?;
    }
    Ok(urls)
}

/// Result of fetching a subscription URL.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FetchedSubscription {
    /// Raw response body (still base64/plain/Clash as delivered).
    pub body: String,
    pub suggested_name: Option<String>,
    pub usage: Option<SubUsage>,
    pub update_interval_hours: Option<u32>,
}

/// Header values extracted from a subscription response.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubHeaderInfo {
    pub name: Option<String>,
    pub usage: Option<SubUsage>,
    pub update_interval_hours: Option<u32>,
}

fn parse_number_u64(s: &str) -> Option<u64> {
    let t = s.trim().trim_matches('"');
    if let Ok(v) = t.parse::<u64>() {
        return Some(v);
    }
    if let Ok(v) = t.parse::<f64>()
        && v.is_finite()
        && v >= 0.0
    {
        return Some(v as u64);
    }
    None
}

fn parse_number_i64(s: &str) -> Option<i64> {
    let t = s.trim().trim_matches('"');
    if let Ok(v) = t.parse::<i64>() {
        return Some(v);
    }
    if let Ok(v) = t.parse::<f64>()
        && v.is_finite()
    {
        return Some(v as i64);
    }
    None
}

/// Parse `upload=..; download=..; total=..; expire=..`.
pub fn parse_subscription_userinfo(value: &str) -> Option<SubUsage> {
    let mut usage = SubUsage::default();
    let mut found = false;
    for part in value.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((key, val)) = part.split_once('=') else {
            continue;
        };
        match key.trim().to_ascii_lowercase().as_str() {
            "upload" => {
                if let Some(v) = parse_number_u64(val) {
                    usage.upload = v;
                    found = true;
                }
            }
            "download" => {
                if let Some(v) = parse_number_u64(val) {
                    usage.download = v;
                    found = true;
                }
            }
            "total" => {
                if let Some(v) = parse_number_u64(val) {
                    usage.total = v;
                    found = true;
                }
            }
            "expire" => {
                if let Some(v) = parse_number_i64(val) {
                    usage.expire = Some(v);
                    found = true;
                }
            }
            _ => {}
        }
    }
    found.then_some(usage)
}

fn decode_rfc2047_q(payload: &str) -> Option<String> {
    let bytes = payload.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'_' => {
                out.push(b' ');
                i += 1;
            }
            b'=' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
                let b = u8::from_str_radix(hex, 16).ok()?;
                out.push(b);
                i += 3;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn decode_rfc2047(input: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = input;
    let mut any = false;
    let mut last_encoded = false;
    while let Some(start) = rest.find("=?") {
        let before = &rest[..start];
        if last_encoded && before.trim().is_empty() {
            // Whitespace between adjacent encoded words is not significant.
        } else {
            out.push_str(before);
        }
        let after = &rest[start + 2..];
        let q1 = after.find('?')?;
        let charset = &after[..q1];
        if !charset.eq_ignore_ascii_case("utf-8") && !charset.eq_ignore_ascii_case("utf8") {
            return None;
        }
        let after2 = &after[q1 + 1..];
        let q2 = after2.find('?')?;
        let encoding = &after2[..q2];
        let after3 = &after2[q2 + 1..];
        let end = after3.find("?=")?;
        let payload = &after3[..end];
        let decoded = if encoding.eq_ignore_ascii_case("B") {
            let bytes = decode_base64_bytes(payload)?;
            String::from_utf8(bytes).ok()?
        } else if encoding.eq_ignore_ascii_case("Q") {
            decode_rfc2047_q(payload)?
        } else {
            return None;
        };
        any = true;
        last_encoded = true;
        out.push_str(&decoded);
        rest = &after3[end + 2..];
    }
    out.push_str(rest);
    if !any {
        return None;
    }
    let t = out.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

/// Parse `profile-title` (plain, `base64:...`, or RFC 2047 `=?utf-8?B?...?=`).
pub fn parse_profile_title(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let unquoted = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(trimmed)
        .trim();
    if let Some(rest) = unquoted
        .strip_prefix("base64:")
        .or_else(|| unquoted.strip_prefix("BASE64:"))
    {
        let decoded = decode_base64_string(rest.trim())?;
        let t = decoded.trim();
        return (!t.is_empty()).then(|| t.to_string());
    }
    if unquoted.contains("=?")
        && let Some(decoded) = decode_rfc2047(unquoted)
    {
        return Some(decoded);
    }
    let t = unquoted.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// Parse `profile-update-interval` as hours (0 / invalid => None).
pub fn parse_update_interval(value: &str) -> Option<u32> {
    let t = value.trim();
    let n = leading_u32(t)?;
    (n > 0).then_some(n)
}

fn strip_disposition_quotes(s: &str) -> &str {
    let t = s.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        &t[1..t.len() - 1]
    } else {
        t
    }
}

fn clean_subscription_filename(raw: &str) -> Option<String> {
    let mut name = raw.trim().trim_matches('"').to_string();
    if name.is_empty() {
        return None;
    }
    // Keep only the final path component (providers sometimes send paths).
    if let Some(idx) = name.rfind(['/', '\\']) {
        name = name[idx + 1..].to_string();
    }
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let base = match name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "txt" | "yaml" | "yml" | "json" | "conf" | "list"
                ) =>
        {
            stem
        }
        _ => name,
    };
    (!base.trim().is_empty()).then(|| base.trim().to_string())
}

/// Parse `content-disposition` preferring `filename*` (RFC 5987) over
/// `filename`. Returns a cleaned base name without common extensions.
pub fn parse_content_disposition(value: &str) -> Option<String> {
    let mut plain: Option<String> = None;
    let mut extended: Option<String> = None;
    for part in value.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((key, val)) = part.split_once('=') else {
            continue;
        };
        let key_l = key.trim().to_ascii_lowercase();
        let val = val.trim();
        if key_l == "filename*" {
            let unquoted = strip_disposition_quotes(val);
            // charset'lang'percent-encoded-value
            let mut pieces = unquoted.splitn(3, '\'');
            let _charset = pieces.next().unwrap_or("");
            let _lang = pieces.next().unwrap_or("");
            let encoded = pieces.next().unwrap_or(unquoted);
            extended = Some(pct_decode(encoded));
        } else if key_l == "filename" {
            plain = Some(strip_disposition_quotes(val).to_string());
        }
    }
    extended
        .as_deref()
        .and_then(clean_subscription_filename)
        .or_else(|| plain.as_deref().and_then(clean_subscription_filename))
}

/// Parse subscription headers. Header names are matched case-insensitively.
pub fn parse_subscription_headers<I, K, V>(headers: I) -> SubHeaderInfo
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: AsRef<str>,
{
    let mut info = SubHeaderInfo::default();
    let mut filename: Option<String> = None;
    for (k, v) in headers {
        let key = k.as_ref().trim().to_ascii_lowercase();
        let val = v.as_ref();
        match key.as_str() {
            "subscription-userinfo" => {
                if info.usage.is_none() {
                    info.usage = parse_subscription_userinfo(val);
                }
            }
            "profile-title" => {
                if info.name.is_none() {
                    info.name = parse_profile_title(val);
                }
            }
            "profile-update-interval" => {
                if info.update_interval_hours.is_none() {
                    info.update_interval_hours = parse_update_interval(val);
                }
            }
            "content-disposition" if filename.is_none() => {
                filename = parse_content_disposition(val);
            }
            _ => {}
        }
    }
    if info.name.is_none() {
        info.name = filename;
    }
    info
}

/// Fetch a subscription URL with a 20 s timeout and redirects enabled.
pub fn fetch_subscription(url: &str, user_agent: &str) -> Result<FetchedSubscription, SubError> {
    fetch_subscription_with_options(
        url,
        &SubFetchOptions {
            user_agent: user_agent.to_string(),
            ..SubFetchOptions::default()
        },
    )
}

/// Fetch a subscription with per-subscription overrides, optional local proxy and
/// optional conversion service. Defaults preserve the plain/Base64/Clash behaviour.
pub fn fetch_subscription_with_options(
    url: &str,
    options: &SubFetchOptions,
) -> Result<FetchedSubscription, SubError> {
    let source_url = url.trim();
    validate_subscription_url(source_url).map_err(SubError::InvalidUrl)?;
    let extra_headers =
        parse_extra_headers_json(&options.headers_json).map_err(SubError::InvalidHeaders)?;

    let request_url = if options.convert_target.trim().is_empty() {
        source_url.to_string()
    } else {
        build_convert_url(&options.convert_url, &options.convert_target, source_url)?
    };
    let parsed = url::Url::parse(&request_url).map_err(|e| SubError::InvalidUrl(e.to_string()))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(SubError::InvalidUrl(
            "only http(s) URLs with a host are supported".to_string(),
        ));
    }

    let ua = if options.user_agent.trim().is_empty() {
        "v2rayN/7.25.6"
    } else {
        options.user_agent.trim()
    };
    let mut builder = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .https_only(parsed.scheme() == "https")
        .redirect(if extra_headers.is_empty() {
            reqwest::redirect::Policy::limited(10)
        } else {
            // Provider-specific headers may contain secrets unknown to reqwest.
            reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 10 || attempt.previous().first()
                    .is_none_or(|url| url.origin() != attempt.url().origin()) {
                    attempt.stop()
                } else {
                    attempt.follow()
                }
            })
        });
    if let Some(proxy_url) = options
        .proxy_url
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        // Disable environment/system proxies, then add the explicit local mixed proxy.
        builder = builder.no_proxy();
        let proxy = reqwest::Proxy::all(proxy_url).map_err(|e| SubError::Request(e.without_url()))?;
        builder = builder.proxy(proxy);
    }
    let client = builder.build().map_err(|e| SubError::Request(e.without_url()))?;

    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::ACCEPT,
        reqwest::header::HeaderValue::from_static("*/*"),
    );
    if let Ok(value) = reqwest::header::HeaderValue::from_str(ua) {
        headers.insert(reqwest::header::USER_AGENT, value);
    }
    // Extra headers override the defaults above (including User-Agent and Accept).
    for (name, value) in &extra_headers {
        let name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| SubError::InvalidHeaders(format!("invalid header name “{name}”")))?;
        let value = reqwest::header::HeaderValue::from_str(value)
            .map_err(|_| SubError::InvalidHeaders(format!("invalid value for header “{name}”")))?;
        headers.insert(name, value);
    }

    let response = client
        .get(parsed)
        .headers(headers)
        .send()
        .map_err(|e| SubError::Request(e.without_url()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(SubError::HttpStatus(status.as_u16()));
    }
    let headers: Vec<(String, String)> = response
        .headers()
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_string(),
                v.to_str().unwrap_or_default().to_string(),
            )
        })
        .collect();
    use std::io::Read;
    const MAX_BODY: usize = 16 * 1024 * 1024;
    let mut bytes = Vec::new();
    response.take(MAX_BODY as u64 + 1).read_to_end(&mut bytes)
        .map_err(|_| SubError::UnsupportedFormat("Incomplete subscription response".into()))?;
    if bytes.len() > MAX_BODY {
        return Err(SubError::TooLarge(bytes.len()));
    }
    let body = String::from_utf8_lossy(&bytes).into_owned();
    let info = parse_subscription_headers(headers);
    Ok(FetchedSubscription {
        body,
        suggested_name: info.name,
        usage: info.usage,
        update_interval_hours: info.update_interval_hours,
    })
}

fn looks_like_clash_yaml(body: &str) -> bool {
    if !body.contains("proxies:") {
        return false;
    }
    for line in body.lines() {
        let no_cr = line.trim_end_matches('\r');
        let stripped = strip_yaml_comment(no_cr);
        if stripped.trim().is_empty() {
            continue;
        }
        let (indent, content) = indent_content(stripped);
        if let Some((key, _)) = split_yaml_key(content)
            && key.eq_ignore_ascii_case("proxies")
            && indent == 0
        {
            return true;
        }
    }
    false
}

/// Parse a subscription response body: plain link list, base64 (std/url-safe,
/// whitespace tolerated, padding optional), or a Clash `proxies:` YAML list.
pub fn parse_subscription_text(body: &str) -> Vec<Result<Profile, LinkError>> {
    let trimmed = body.trim().trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return vec![Err(LinkError::Empty)];
    }
    if looks_like_clash_yaml(trimmed) {
        return parse_clash_yaml(trimmed);
    }
    if trimmed.contains("://") {
        return parse_links(trimmed);
    }
    match decode_base64_string(trimmed) {
        Some(decoded) => {
            let decoded = decoded.trim().trim_start_matches('\u{feff}').trim();
            if decoded.is_empty() {
                return vec![Err(LinkError::Empty)];
            }
            if looks_like_clash_yaml(decoded) {
                parse_clash_yaml(decoded)
            } else {
                parse_links(decoded)
            }
        }
        None => vec![Err(LinkError::InvalidBase64(
            "subscription body is neither a link list, base64, nor Clash YAML".to_string(),
        ))],
    }
}

/// Decode and parse a fetched subscription body.
pub fn parse_subscription_body(fetched: &FetchedSubscription) -> Vec<Result<Profile, LinkError>> {
    parse_subscription_text(&fetched.body)
}

// ---------------------------------------------------------------------------
// Minimal Clash YAML subset parser (enough for `proxies:` lists without
// pulling in a full YAML dependency).

#[derive(Debug, Clone, PartialEq, Eq)]
enum Yaml {
    Null,
    Scalar(String),
    Seq(Vec<Yaml>),
    Map(Vec<(String, Yaml)>),
}

#[derive(Debug, Clone)]
struct YLine {
    indent: usize,
    content: String,
}

fn strip_yaml_comment(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escape = false;
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i] as char;
        if in_double {
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                in_double = false;
            }
        } else if in_single {
            if c == '\'' {
                if i + 1 < bytes.len() && bytes[i + 1] as char == '\'' {
                    i += 1;
                } else {
                    in_single = false;
                }
            }
        } else {
            match c {
                '"' => in_double = true,
                '\'' => in_single = true,
                '#' if i == 0 || (bytes[i - 1] as char).is_whitespace() => {
                    return &s[..i];
                }
                _ => {}
            }
        }
        i += 1;
    }
    s
}

fn indent_content(line: &str) -> (usize, &str) {
    let mut indent = 0usize;
    let mut byte_idx = 0usize;
    for (i, ch) in line.char_indices() {
        match ch {
            ' ' => {
                indent += 1;
                byte_idx = i + 1;
            }
            '\t' => {
                indent += 2;
                byte_idx = i + 1;
            }
            _ => break,
        }
    }
    (indent, line[byte_idx..].trim_end())
}

fn split_yaml_key(s: &str) -> Option<(String, String)> {
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let mut quote: Option<char> = None;
    let mut escape = false;
    let mut depth = 0i32;
    for (idx, &(byte_pos, c)) in chars.iter().enumerate() {
        if let Some(q) = quote {
            if q == '"' {
                if escape {
                    escape = false;
                } else if c == '\\' {
                    escape = true;
                } else if c == '"' {
                    quote = None;
                }
            } else if c == '\'' {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '[' | '{' => depth += 1,
            ']' | '}' => depth -= 1,
            ':' if depth == 0 => {
                let is_sep = match chars.get(idx + 1) {
                    None => true,
                    Some(&(_, next)) => next.is_whitespace(),
                };
                if is_sep {
                    let raw_key = s[..byte_pos].trim();
                    let key = unquote_yaml_scalar(raw_key);
                    if key.is_empty() {
                        return None;
                    }
                    let val = s[byte_pos + 1..].trim().to_string();
                    return Some((key, val));
                }
            }
            _ => {}
        }
    }
    None
}

fn unquote_yaml_scalar(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        if let Ok(parsed) = serde_json::from_str::<String>(t) {
            return parsed;
        }
        return t[1..t.len() - 1].to_string();
    }
    if t.len() >= 2 && t.starts_with('\'') && t.ends_with('\'') {
        return t[1..t.len() - 1].replace("''", "'");
    }
    t.to_string()
}

fn split_top_level(s: &str, sep: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escape = false;
    let mut depth = 0i32;
    for c in s.chars() {
        if let Some(q) = quote {
            cur.push(c);
            if q == '"' {
                if escape {
                    escape = false;
                } else if c == '\\' {
                    escape = true;
                } else if c == '"' {
                    quote = None;
                }
            } else if c == '\'' {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                quote = Some(c);
                cur.push(c);
            }
            '[' | '{' => {
                depth += 1;
                cur.push(c);
            }
            ']' | '}' => {
                depth -= 1;
                cur.push(c);
            }
            _ if c == sep && depth == 0 => {
                parts.push(cur.trim().to_string());
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() || !parts.is_empty() {
        parts.push(cur.trim().to_string());
    }
    parts
}

fn parse_yaml_inline(raw: &str) -> Result<Yaml, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(Yaml::Null);
    }
    if s.starts_with('[') {
        if !s.ends_with(']') {
            return Err("unclosed flow sequence".to_string());
        }
        let inner = &s[1..s.len() - 1];
        if inner.trim().is_empty() {
            return Ok(Yaml::Seq(Vec::new()));
        }
        let mut items = Vec::new();
        for part in split_top_level(inner, ',') {
            if part.is_empty() {
                continue;
            }
            items.push(parse_yaml_inline(&part)?);
        }
        return Ok(Yaml::Seq(items));
    }
    if s.starts_with('{') {
        if !s.ends_with('}') {
            return Err("unclosed flow mapping".to_string());
        }
        let inner = &s[1..s.len() - 1];
        if inner.trim().is_empty() {
            return Ok(Yaml::Map(Vec::new()));
        }
        let mut pairs = Vec::new();
        for part in split_top_level(inner, ',') {
            if part.is_empty() {
                continue;
            }
            let (k, v) = split_yaml_key(&part)
                .ok_or_else(|| format!("invalid flow mapping entry: {part}"))?;
            pairs.push((k, parse_yaml_inline(&v)?));
        }
        return Ok(Yaml::Map(pairs));
    }
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        if let Ok(parsed) = serde_json::from_str::<String>(s) {
            return Ok(Yaml::Scalar(parsed));
        }
        return Ok(Yaml::Scalar(s[1..s.len() - 1].to_string()));
    }
    if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        return Ok(Yaml::Scalar(s[1..s.len() - 1].replace("''", "'")));
    }
    Ok(Yaml::Scalar(s.to_string()))
}

fn parse_yaml_map(lines: &[YLine], pos: &mut usize, indent: usize) -> Result<Yaml, String> {
    let mut pairs = Vec::new();
    while *pos < lines.len() {
        let line = &lines[*pos];
        if line.indent < indent {
            break;
        }
        if line.indent > indent {
            return Err("unexpected indentation in mapping".to_string());
        }
        if line.content == "-" || line.content.starts_with("- ") {
            break;
        }
        let (key, val_raw) = split_yaml_key(&line.content)
            .ok_or_else(|| format!("expected 'key: value' near '{}'", line.content))?;
        *pos += 1;
        let val = if !val_raw.trim().is_empty() {
            parse_yaml_inline(&val_raw)?
        } else if *pos < lines.len() && lines[*pos].indent > indent {
            parse_yaml_node(lines, pos)?
        } else {
            Yaml::Null
        };
        pairs.push((key, val));
    }
    Ok(Yaml::Map(pairs))
}

fn parse_yaml_seq(lines: &[YLine], pos: &mut usize, indent: usize) -> Result<Yaml, String> {
    let mut items = Vec::new();
    while *pos < lines.len() {
        let line = &lines[*pos];
        if line.indent != indent {
            break;
        }
        if !(line.content == "-" || line.content.starts_with("- ")) {
            break;
        }
        let after_dash = &line.content[1..];
        let rest = after_dash.trim();
        *pos += 1;
        if rest.is_empty() {
            if *pos < lines.len() && lines[*pos].indent > indent {
                items.push(parse_yaml_node(lines, pos)?);
            } else {
                items.push(Yaml::Null);
            }
            continue;
        }
        let spaces = after_dash.chars().take_while(|c| *c == ' ').count();
        let content_indent = indent + 1 + spaces;
        if rest.starts_with('{') || rest.starts_with('[') {
            items.push(parse_yaml_inline(rest)?);
            while *pos < lines.len() && lines[*pos].indent > indent {
                *pos += 1;
            }
            continue;
        }
        if split_yaml_key(rest).is_some() {
            let mut sub = vec![YLine {
                indent: content_indent,
                content: rest.to_string(),
            }];
            let mut j = *pos;
            while j < lines.len() && lines[j].indent > indent {
                let mut l = lines[j].clone();
                if l.indent < content_indent {
                    l.indent = content_indent;
                }
                sub.push(l);
                j += 1;
            }
            *pos = j;
            let mut sub_pos = 0;
            items.push(parse_yaml_map(&sub, &mut sub_pos, content_indent)?);
            continue;
        }
        items.push(parse_yaml_inline(rest)?);
        while *pos < lines.len() && lines[*pos].indent > indent {
            *pos += 1;
        }
    }
    Ok(Yaml::Seq(items))
}

fn parse_yaml_node(lines: &[YLine], pos: &mut usize) -> Result<Yaml, String> {
    if *pos >= lines.len() {
        return Ok(Yaml::Null);
    }
    let indent = lines[*pos].indent;
    let content = &lines[*pos].content;
    if content == "-" || content.starts_with("- ") {
        parse_yaml_seq(lines, pos, indent)
    } else {
        parse_yaml_map(lines, pos, indent)
    }
}

enum ProxiesBlock {
    Inline(String),
    Block(Vec<YLine>),
    Missing,
}

fn extract_proxies_block(yaml: &str) -> ProxiesBlock {
    let raw_lines: Vec<&str> = yaml.lines().collect();
    let mut found_idx = None;
    let mut key_indent = 0usize;
    let mut inline_val: Option<String> = None;
    for (idx, raw) in raw_lines.iter().enumerate() {
        let no_cr = raw.trim_end_matches('\r');
        let stripped = strip_yaml_comment(no_cr);
        if stripped.trim().is_empty() {
            continue;
        }
        let (indent, content) = indent_content(stripped);
        if let Some((key, val)) = split_yaml_key(content)
            && key.eq_ignore_ascii_case("proxies")
        {
            found_idx = Some(idx);
            key_indent = indent;
            let v = val.trim();
            if !v.is_empty() {
                inline_val = Some(v.to_string());
            }
            break;
        }
    }
    let Some(start) = found_idx else {
        return ProxiesBlock::Missing;
    };
    if let Some(v) = inline_val {
        return ProxiesBlock::Inline(v);
    }
    let mut lines = Vec::new();
    for raw in raw_lines.iter().skip(start + 1) {
        let no_cr = raw.trim_end_matches('\r');
        let stripped = strip_yaml_comment(no_cr);
        if stripped.trim().is_empty() {
            continue;
        }
        let (indent, content) = indent_content(stripped);
        let is_dash = content == "-" || content.starts_with("- ");
        if indent <= key_indent && !is_dash {
            break;
        }
        if content.is_empty() {
            continue;
        }
        lines.push(YLine {
            indent,
            content: content.to_string(),
        });
    }
    ProxiesBlock::Block(lines)
}

fn yaml_to_json(node: &Yaml) -> JsonValue {
    match node {
        Yaml::Null => JsonValue::Null,
        Yaml::Scalar(s) => {
            if s.eq_ignore_ascii_case("true") {
                JsonValue::Bool(true)
            } else if s.eq_ignore_ascii_case("false") {
                JsonValue::Bool(false)
            } else if let Ok(n) = s.parse::<i64>() {
                JsonValue::Number(n.into())
            } else if let Ok(n) = s.parse::<f64>() {
                serde_json::Number::from_f64(n)
                    .map(JsonValue::Number)
                    .unwrap_or_else(|| JsonValue::String(s.clone()))
            } else {
                JsonValue::String(s.clone())
            }
        }
        Yaml::Seq(items) => JsonValue::Array(items.iter().map(yaml_to_json).collect()),
        Yaml::Map(pairs) => {
            let mut map = JsonMap::new();
            for (k, v) in pairs {
                map.insert(k.clone(), yaml_to_json(v));
            }
            JsonValue::Object(map)
        }
    }
}

fn yaml_scalar(node: &Yaml) -> Option<&str> {
    match node {
        Yaml::Scalar(s) => {
            let t = s.trim();
            (!t.is_empty()).then_some(t)
        }
        _ => None,
    }
}

fn yaml_map_get<'a>(node: &'a Yaml, key: &str) -> Option<&'a Yaml> {
    if let Yaml::Map(pairs) = node {
        for (k, v) in pairs.iter().rev() {
            if k.eq_ignore_ascii_case(key) {
                return Some(v);
            }
        }
    }
    None
}

fn map_str(node: &Yaml, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(v) = yaml_map_get(node, key).and_then(yaml_scalar) {
            return Some(v.to_string());
        }
    }
    None
}

fn map_bool(node: &Yaml, keys: &[&str]) -> Option<bool> {
    map_str(node, keys).map(|s| {
        matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "true" | "1" | "yes" | "on"
        )
    })
}

fn map_u32(node: &Yaml, keys: &[&str]) -> Option<u32> {
    map_str(node, keys).and_then(|s| leading_u32(&s))
}

fn yaml_first_scalar_or_seq(node: &Yaml) -> Option<String> {
    match node {
        Yaml::Scalar(s) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        }
        Yaml::Seq(items) => items.iter().find_map(yaml_scalar).map(|s| s.to_string()),
        _ => None,
    }
}

fn map_alpn(node: &Yaml) -> Vec<String> {
    match yaml_map_get(node, "alpn") {
        Some(Yaml::Seq(items)) => items
            .iter()
            .filter_map(yaml_scalar)
            .map(|s| s.to_string())
            .collect(),
        Some(Yaml::Scalar(s)) => split_alpn(s),
        _ => Vec::new(),
    }
}

fn map_transport_opts_host(node: &Yaml) -> Option<String> {
    let headers = yaml_map_get(node, "headers")?;
    let host = yaml_map_get(headers, "Host").or_else(|| yaml_map_get(headers, "host"))?;
    yaml_first_scalar_or_seq(host)
}

fn plugin_opts_from_yaml(plugin: Option<&str>, opts: &Yaml) -> Option<String> {
    if let Yaml::Scalar(s) = opts {
        let t = s.trim();
        return (!t.is_empty()).then(|| t.to_string());
    }
    let Yaml::Map(pairs) = opts else {
        return None;
    };
    let is_obfs = plugin
        .map(|p| p.to_ascii_lowercase().contains("obfs"))
        .unwrap_or(false);
    let mut parts = Vec::new();
    for (k, v) in pairs {
        let key_l = k.to_ascii_lowercase();
        let val = match v {
            Yaml::Scalar(s) => s.trim().to_string(),
            Yaml::Seq(items) => items
                .iter()
                .filter_map(yaml_scalar)
                .collect::<Vec<_>>()
                .join(","),
            _ => continue,
        };
        let truthy = matches!(val.to_ascii_lowercase().as_str(), "true" | "1" | "yes");
        if is_obfs {
            match key_l.as_str() {
                "mode" | "obfs" => parts.push(format!("obfs={val}")),
                "host" => parts.push(format!("obfs-host={val}")),
                _ => {
                    if truthy {
                        parts.push(key_l);
                    } else if !val.is_empty() {
                        parts.push(format!("{key_l}={val}"));
                    }
                }
            }
        } else {
            match key_l.as_str() {
                "mode" if val.eq_ignore_ascii_case("websocket") => {}
                _ if truthy => parts.push(key_l),
                _ if !val.is_empty() => parts.push(format!("{key_l}={val}")),
                _ => {}
            }
        }
    }
    (!parts.is_empty()).then(|| parts.join(";"))
}

fn apply_clash_transport(p: &mut Profile, item: &Yaml, network: &str) -> Result<(), LinkError> {
    p.network = network.to_string();
    match network {
        "ws" => {
            if let Some(opts) = yaml_map_get(item, "ws-opts") {
                if let Some(path) = map_str(opts, &["path"]) {
                    p.path = Some(path);
                }
                if let Some(host) = map_transport_opts_host(opts) {
                    p.host = Some(host);
                }
            }
        }
        "httpupgrade" => {
            let opts =
                yaml_map_get(item, "httpupgrade-opts").or_else(|| yaml_map_get(item, "ws-opts"));
            if let Some(opts) = opts {
                if let Some(path) = map_str(opts, &["path"]) {
                    p.path = Some(path);
                }
                if let Some(host) =
                    map_str(opts, &["host"]).or_else(|| map_transport_opts_host(opts))
                {
                    p.host = Some(host);
                }
            }
        }
        "grpc" => {
            if let Some(opts) = yaml_map_get(item, "grpc-opts")
                && let Some(sn) = map_str(
                    opts,
                    &[
                        "grpc-service-name",
                        "service-name",
                        "service_name",
                        "serviceName",
                    ],
                )
            {
                p.service_name = Some(sn);
            }
        }
        "http" => {
            if let Some(opts) = yaml_map_get(item, "h2-opts") {
                if let Some(path) = map_str(opts, &["path"]) {
                    p.path = Some(path);
                }
                if let Some(host) = yaml_map_get(opts, "host").and_then(yaml_first_scalar_or_seq) {
                    p.host = Some(host);
                }
            } else if let Some(opts) = yaml_map_get(item, "http-opts") {
                if let Some(path) = map_str(opts, &["path"]) {
                    p.path = Some(path);
                }
                if let Some(host) = map_transport_opts_host(opts) {
                    p.host = Some(host);
                }
            }
        }
        "xhttp" => {
            if let Some(opts) = yaml_map_get(item, "xhttp-opts") {
                if let Some(path) = map_str(opts, &["path"]) {
                    p.path = Some(path);
                }
                if let Some(host) = map_str(opts, &["host"]) {
                    p.host = Some(host);
                }
                if let Some(mode) = map_str(opts, &["mode"]) {
                    p.mode = Some(mode.to_ascii_lowercase());
                }
                if let Some(extra) = yaml_map_get(opts, "extra") {
                    match extra {
                        Yaml::Scalar(s) if !s.trim().is_empty() => {
                            p.xhttp_extra = Some(s.trim().to_string());
                        }
                        Yaml::Map(_) | Yaml::Seq(_) => {
                            p.xhttp_extra = Some(yaml_to_json(extra).to_string());
                        }
                        _ => {}
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn parse_clash_port(item: &Yaml, keys: &[&str]) -> Result<u16, LinkError> {
    let port_str = map_str(item, keys).ok_or(LinkError::MissingField("port"))?;
    parse_u16_text(&port_str, false)
}

fn parse_clash_profile(item: &Yaml) -> Result<Profile, LinkError> {
    let ty = map_str(item, &["type"])
        .ok_or(LinkError::MissingField("type"))?
        .to_ascii_lowercase();
    let name = map_str(item, &["name", "remarks"]);

    let mut p = Profile {
        protocol: match ty.as_str() {
            "ss" | "shadowsocks" => Protocol::Shadowsocks,
            "vmess" => Protocol::Vmess,
            "vless" => Protocol::Vless,
            "trojan" => Protocol::Trojan,
            "hysteria2" | "hy2" => Protocol::Hysteria2,
            "hysteria" => Protocol::Hysteria,
            "tuic" => Protocol::Tuic,
            "wireguard" | "wg" => Protocol::WireGuard,
            "anytls" => Protocol::AnyTls,
            "socks" | "socks5" | "socks5h" => Protocol::Socks,
            "http" | "https" => Protocol::Http,
            "naive" | "naiveproxy" => Protocol::Naive,
            "masque" => Protocol::Masque,
            other => {
                return Err(LinkError::UnsupportedFormat(format!(
                    "Clash proxy type not supported: {other}"
                )));
            }
        },
        ..Profile::default()
    };

    // WireGuard may put the peer endpoint under `peers:`.
    let peers = yaml_map_get(item, "peers");
    let wg_peer_first = peers.and_then(|p| match p {
        Yaml::Seq(items) => items.first(),
        _ => None,
    });

    if p.protocol == Protocol::WireGuard {
        let address = map_str(item, &["server", "address"])
            .or_else(|| wg_peer_first.and_then(|peer| map_str(peer, &["address", "server"])))
            .ok_or(LinkError::MissingField("address"))?;
        let port = if map_str(item, &["port"]).is_some() {
            parse_clash_port(item, &["port"])?
        } else {
            let Some(peer) = wg_peer_first else {
                return Err(LinkError::MissingField("port"));
            };
            parse_clash_port(peer, &["port"])?
        };
        p.address = address;
        p.port = port;
    } else {
        p.address =
            map_str(item, &["server", "address"]).ok_or(LinkError::MissingField("address"))?;
        p.port = parse_clash_port(item, &["port"])?;
    }

    let network = map_str(item, &["network"])
        .map(|n| normalize_network(&n))
        .unwrap_or_else(|| "tcp".to_string());
    let tls_flag = map_bool(item, &["tls"]);
    let reality_opts = yaml_map_get(item, "reality-opts");
    let sni = map_str(item, &["servername", "sni"]);
    let fp = map_str(item, &["client-fingerprint", "fingerprint"]);
    let insecure = map_bool(item, &["skip-cert-verify"]).unwrap_or(false);
    let alpn = map_alpn(item);

    p.tls = if reality_opts.is_some() {
        TlsMode::Reality
    } else {
        match p.protocol {
            Protocol::Trojan
            | Protocol::Hysteria
            | Protocol::Hysteria2
            | Protocol::Tuic
            | Protocol::AnyTls => TlsMode::Tls,
            _ if tls_flag.unwrap_or(false) => TlsMode::Tls,
            _ => TlsMode::None,
        }
    };
    p.sni = sni;
    p.fingerprint = fp;
    p.allow_insecure = insecure;
    p.alpn = alpn;

    if let Some(ro) = reality_opts {
        p.public_key = map_str(ro, &["public-key", "public_key", "pbk"]);
        p.short_id = map_str(ro, &["short-id", "short_id", "sid"]);
    }

    match p.protocol {
        Protocol::Shadowsocks => {
            p.method = Some(
                map_str(item, &["cipher", "method"]).ok_or(LinkError::MissingField("method"))?,
            );
            p.password =
                Some(map_str(item, &["password"]).ok_or(LinkError::MissingField("password"))?);
            p.plugin = map_str(item, &["plugin"]);
            if let Some(plugin) = p.plugin.clone()
                && (plugin.eq_ignore_ascii_case("simple-obfs")
                    || plugin.eq_ignore_ascii_case("obfs"))
            {
                p.plugin = Some("obfs-local".to_string());
            }
            if let Some(opts) = yaml_map_get(item, "plugin-opts") {
                p.plugin_opts = plugin_opts_from_yaml(p.plugin.as_deref(), opts);
            }
            p.network = "tcp".to_string();
        }
        Protocol::Vmess => {
            p.uuid = Some(map_str(item, &["uuid", "id"]).ok_or(LinkError::MissingField("uuid"))?);
            p.encryption = Some(
                map_str(item, &["cipher", "scy", "security"]).unwrap_or_else(|| "auto".to_string()),
            );
            if let Some(aid) = map_str(item, &["alterid", "alter-id", "aid"]) {
                p.alter_id = aid.trim().parse::<u16>().unwrap_or(0);
            }
            apply_clash_transport(&mut p, item, &network)?;
        }
        Protocol::Vless => {
            p.uuid = Some(map_str(item, &["uuid", "id"]).ok_or(LinkError::MissingField("uuid"))?);
            p.encryption =
                Some(map_str(item, &["encryption"]).unwrap_or_else(|| "none".to_string()));
            p.flow = map_str(item, &["flow"]);
            apply_clash_transport(&mut p, item, &network)?;
        }
        Protocol::Trojan => {
            p.password =
                Some(map_str(item, &["password"]).ok_or(LinkError::MissingField("password"))?);
            apply_clash_transport(&mut p, item, &network)?;
        }
        Protocol::Hysteria2 => {
            p.password = Some(
                map_str(item, &["password", "auth"]).ok_or(LinkError::MissingField("password"))?,
            );
            p.tls = TlsMode::Tls;
            p.network = "quic".to_string();
            p.obfs = map_str(item, &["obfs"]).map(|s| s.to_ascii_lowercase());
            p.obfs_password = map_str(item, &["obfs-password", "obfspassword", "obfs_password"]);
            p.ports = map_str(item, &["ports"]);
            p.up_mbps = map_u32(item, &["up", "up-mbps", "upmbps"]);
            p.down_mbps = map_u32(item, &["down", "down-mbps", "downmbps"]);
        }
        Protocol::Hysteria => {
            p.password = Some(
                map_str(item, &["auth-str", "auth_str", "auth"])
                    .ok_or(LinkError::MissingField("password"))?,
            );
            p.tls = TlsMode::Tls;
            p.network = "quic".to_string();
            p.obfs = map_str(item, &["obfs"]);
            p.obfs_password = map_str(item, &["obfsparam", "obfs-param", "obfs-password"]);
            p.mode = map_str(item, &["protocol", "mode"]).map(|s| s.to_ascii_lowercase());
            p.up_mbps = map_u32(item, &["up", "up-mbps", "upmbps"]);
            p.down_mbps = map_u32(item, &["down", "down-mbps", "downmbps"]);
        }
        Protocol::Tuic => {
            p.uuid = Some(map_str(item, &["uuid", "id"]).ok_or(LinkError::MissingField("uuid"))?);
            p.password =
                Some(map_str(item, &["password"]).ok_or(LinkError::MissingField("password"))?);
            p.tls = TlsMode::Tls;
            p.network = "quic".to_string();
            p.congestion_control = map_str(
                item,
                &[
                    "congestion-controller",
                    "congestion_control",
                    "congestion-control",
                ],
            )
            .map(|s| s.to_ascii_lowercase());
            p.udp_relay_mode = map_str(item, &["udp-relay-mode", "udp_relay_mode"])
                .map(|s| s.to_ascii_lowercase());
        }
        Protocol::WireGuard => {
            p.private_key = Some(
                map_str(item, &["private-key", "private_key", "privatekey"])
                    .ok_or(LinkError::MissingField("private_key"))?,
            );
            let peer_public = map_str(
                item,
                &["public-key", "public_key", "publickey", "peer-public-key"],
            )
            .or_else(|| wg_peer_first.and_then(|peer| map_str(peer, &["public-key", "public_key"])))
            .ok_or(LinkError::MissingField("peer_public_key"))?;
            p.peer_public_key = Some(peer_public);
            p.preshared_key = map_str(item, &["preshared-key", "preshared_key", "pre-shared-key"]);
            let addresses: Vec<String> =
                match yaml_map_get(item, "ip").or_else(|| yaml_map_get(item, "address")) {
                    Some(Yaml::Seq(items)) => items
                        .iter()
                        .filter_map(yaml_scalar)
                        .map(normalize_cidr)
                        .collect(),
                    Some(Yaml::Scalar(s)) => s
                        .split(',')
                        .map(normalize_cidr)
                        .filter(|s| !s.is_empty())
                        .collect(),
                    _ => Vec::new(),
                };
            if addresses.is_empty() {
                return Err(LinkError::MissingField("local_address"));
            }
            p.local_address = addresses;
            p.reserved = match yaml_map_get(item, "reserved") {
                Some(Yaml::Seq(items)) => {
                    let joined = items
                        .iter()
                        .filter_map(yaml_scalar)
                        .collect::<Vec<_>>()
                        .join(",");
                    parse_reserved(&joined)?
                }
                Some(Yaml::Scalar(s)) => parse_reserved(s)?,
                _ => Vec::new(),
            };
            p.mtu = map_u32(item, &["mtu"]).filter(|v| *v > 0);
            p.network = "udp".to_string();
            p.tls = TlsMode::None;
        }
        Protocol::AnyTls => {
            p.password =
                Some(map_str(item, &["password"]).ok_or(LinkError::MissingField("password"))?);
            p.tls = TlsMode::Tls;
            p.network = "tcp".to_string();
        }
        Protocol::Naive => {
            p.password =
                Some(map_str(item, &["password"]).ok_or(LinkError::MissingField("password"))?);
            p.username = map_str(item, &["username", "user"]);
            p.tls = TlsMode::Tls;
            p.network = if network == "quic" {
                "quic".to_string()
            } else {
                "tcp".to_string()
            };
        }
        Protocol::Masque => {
            p.username = map_str(item, &["username", "user"]);
            p.password = map_str(item, &["password", "token"]);
            p.tls = TlsMode::Tls;
            p.network = "quic".to_string();
        }
        Protocol::Socks => {
            p.username = map_str(item, &["username", "user"]);
            p.password = map_str(item, &["password"]);
            p.network = "tcp".to_string();
            if tls_flag.unwrap_or(false) {
                p.tls = TlsMode::Tls;
            }
        }
        Protocol::Http => {
            p.username = map_str(item, &["username", "user"]);
            p.password = map_str(item, &["password"]);
            p.network = "tcp".to_string();
            if tls_flag.unwrap_or(false) {
                p.tls = TlsMode::Tls;
            }
        }
        _ => {}
    }

    p.remarks = match name {
        Some(n) if !n.trim().is_empty() => n.trim().to_string(),
        _ => {
            if !p.address.trim().is_empty() && p.port != 0 {
                p.endpoint()
            } else {
                p.protocol.label().to_string()
            }
        }
    };
    p.raw_link = None;
    p.added_at = now_unix();
    p.assign_id();
    Ok(p)
}

fn parse_clash_yaml(body: &str) -> Vec<Result<Profile, LinkError>> {
    match extract_proxies_block(body) {
        ProxiesBlock::Missing => vec![Err(LinkError::UnsupportedFormat(
            "Clash YAML: missing top-level 'proxies:'".to_string(),
        ))],
        ProxiesBlock::Inline(val) => {
            let node = match parse_yaml_inline(&val) {
                Ok(n) => n,
                Err(e) => {
                    return vec![Err(LinkError::UnsupportedFormat(format!(
                        "Clash YAML parse error: {e}"
                    )))];
                }
            };
            match node {
                Yaml::Seq(items) => {
                    if items.is_empty() {
                        return vec![Err(LinkError::UnsupportedFormat(
                            "Clash YAML: no proxies in list".to_string(),
                        ))];
                    }
                    items.iter().map(parse_clash_profile).collect()
                }
                Yaml::Null => vec![Err(LinkError::UnsupportedFormat(
                    "Clash YAML: no proxies in list".to_string(),
                ))],
                _ => vec![Err(LinkError::UnsupportedFormat(
                    "Clash YAML: 'proxies' must be a list".to_string(),
                ))],
            }
        }
        ProxiesBlock::Block(lines) => {
            let Some(seq_indent) = lines
                .iter()
                .find(|l| l.content == "-" || l.content.starts_with("- "))
                .map(|l| l.indent)
            else {
                return vec![Err(LinkError::UnsupportedFormat(
                    "Clash YAML: empty proxies list".to_string(),
                ))];
            };
            let mut chunks: Vec<Vec<YLine>> = Vec::new();
            let mut current: Option<Vec<YLine>> = None;
            for line in lines {
                let is_dash = line.content == "-" || line.content.starts_with("- ");
                if line.indent == seq_indent && is_dash {
                    if let Some(chunk) = current.take() {
                        chunks.push(chunk);
                    }
                    current = Some(vec![line]);
                } else if let Some(chunk) = current.as_mut()
                    && line.indent > seq_indent
                {
                    chunk.push(line);
                }
            }
            if let Some(chunk) = current.take() {
                chunks.push(chunk);
            }
            if chunks.is_empty() {
                return vec![Err(LinkError::UnsupportedFormat(
                    "Clash YAML: no proxies found".to_string(),
                ))];
            }
            chunks
                .into_iter()
                .map(|chunk| {
                    let mut pos = 0;
                    let node = parse_yaml_node(&chunk, &mut pos).map_err(|e| {
                        LinkError::UnsupportedFormat(format!("Clash YAML parse error: {e}"))
                    })?;
                    let item = match node {
                        Yaml::Seq(mut items) if items.len() == 1 => items.remove(0),
                        _ => {
                            return Err(LinkError::UnsupportedFormat(
                                "Clash YAML: invalid proxy item".to_string(),
                            ));
                        }
                    };
                    parse_clash_profile(&item)
                })
                .collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::{STANDARD, URL_SAFE};

    fn b64(s: &str) -> String {
        STANDARD.encode(s)
    }

    fn b64_url(s: &str) -> String {
        URL_SAFE.encode(s)
    }

    #[test]
    fn userinfo_header_variants() {
        let u = parse_subscription_userinfo(
            " upload=1073741824; download=3221225472; total=107374182400; expire=1800000000 ",
        )
        .unwrap();
        assert_eq!(u.upload, 1_073_741_824);
        assert_eq!(u.download, 3_221_225_472);
        assert_eq!(u.total, 107_374_182_400);
        assert_eq!(u.expire, Some(1_800_000_000));
        assert_eq!(u.used(), 4_294_967_296);
        assert_eq!(u.remaining(), 103_079_215_104);
        assert!((u.percent() - 4.0).abs() < 1e-9);

        let partial = parse_subscription_userinfo("UPLOAD=1.5; TOTAL=\"100\"; bogus=1").unwrap();
        assert_eq!(partial.upload, 1);
        assert_eq!(partial.total, 100);
        assert_eq!(partial.download, 0);
        assert_eq!(partial.expire, None);

        assert_eq!(parse_subscription_userinfo(""), None);
        assert_eq!(parse_subscription_userinfo("foo=1; bar=2"), None);
        // Invalid entries don't panic and partial valid data still parses.
        let mixed = parse_subscription_userinfo("upload=abc; download=12; expire=nope").unwrap();
        assert_eq!(mixed.download, 12);
        assert_eq!(mixed.upload, 0);
    }

    #[test]
    fn profile_title_variants() {
        assert_eq!(parse_profile_title("My Sub"), Some("My Sub".to_string()));
        assert_eq!(
            parse_profile_title("  \"Quoted Sub\"  "),
            Some("Quoted Sub".to_string())
        );
        assert_eq!(
            parse_profile_title(&format!("base64:{}", b64("Base64 Sub \u{1f680}"))),
            Some("Base64 Sub \u{1f680}".to_string())
        );
        assert_eq!(
            parse_profile_title(&format!(
                "BASE64:{}",
                b64_url("UrlSafe Sub").trim_end_matches('=')
            )),
            Some("UrlSafe Sub".to_string())
        );
        assert_eq!(
            parse_profile_title(&format!("=?utf-8?B?{}?=", b64("RFC2047 Sub"))),
            Some("RFC2047 Sub".to_string())
        );
        // Consecutive encoded words.
        assert_eq!(
            parse_profile_title(&format!(
                "=?UTF-8?B?{}?= =?utf-8?B?{}?=",
                b64("Hello "),
                b64("World")
            )),
            Some("Hello World".to_string())
        );
        assert_eq!(
            parse_profile_title("=?utf-8?Q?Hello_World?="),
            Some("Hello World".to_string())
        );
        assert_eq!(parse_profile_title("base64:!!!notbase64"), None);
        assert_eq!(parse_profile_title("   "), None);
        assert_eq!(parse_profile_title(""), None);
    }

    #[test]
    fn update_interval_and_content_disposition() {
        assert_eq!(parse_update_interval("24"), Some(24));
        assert_eq!(parse_update_interval(" 12 "), Some(12));
        assert_eq!(parse_update_interval("0"), None);
        assert_eq!(parse_update_interval("abc"), None);
        assert_eq!(parse_update_interval("6h"), Some(6));

        assert_eq!(
            parse_content_disposition("attachment; filename=\"bifrost-sub.txt\""),
            Some("bifrost-sub".to_string())
        );
        assert_eq!(
            parse_content_disposition("inline; filename*=UTF-8''My%20%F0%9F%9A%80%20Sub.yaml"),
            Some("My 🚀 Sub".to_string())
        );
        assert_eq!(
            parse_content_disposition(
                "attachment; filename=\"fallback.txt\"; filename*=UTF-8''preferred%20name.json"
            ),
            Some("preferred name".to_string())
        );
        assert_eq!(
            parse_content_disposition("attachment; filename=plain_no_ext"),
            Some("plain_no_ext".to_string())
        );
        assert_eq!(
            parse_content_disposition("attachment; filename=\"../dir/sub.txt\""),
            Some("sub".to_string())
        );
        assert_eq!(parse_content_disposition("attachment"), None);
        assert_eq!(parse_content_disposition("attachment; filename=\"\""), None);
    }

    #[test]
    fn header_set_prefers_profile_title_and_matches_case() {
        let info = parse_subscription_headers(vec![
            ("Subscription-Userinfo", "upload=1; download=2; total=10"),
            ("Profile-Title", "base64:VGl0bGU="),
            ("Profile-Update-Interval", "6"),
            ("Content-Disposition", "attachment; filename=fallback.txt"),
        ]);
        assert_eq!(info.name.as_deref(), Some("Title"));
        assert_eq!(info.update_interval_hours, Some(6));
        assert_eq!(info.usage.unwrap().used(), 3);

        let fallback = parse_subscription_headers(vec![(
            "content-disposition",
            "attachment; filename=\"from-filename.txt\"",
        )]);
        assert_eq!(fallback.name.as_deref(), Some("from-filename"));
        assert_eq!(fallback.usage, None);
        assert_eq!(fallback.update_interval_hours, None);
    }

    #[test]
    fn body_plain_links_and_fetched_wrapper() {
        let text = "# comment\ntrojan://secret@tr.example.net:443?security=tls#T\n\nvless://11111111-2222-3333-4444-555555555555@vl.example.net:443?security=tls#V\n";
        let out = parse_subscription_text(text);
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|r| r.is_ok()));
        let fetched = FetchedSubscription {
            body: text.to_string(),
            suggested_name: Some("Sub".into()),
            usage: None,
            update_interval_hours: None,
        };
        let parsed = parse_subscription_body(&fetched);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].as_ref().unwrap().remarks, "T");
    }

    #[test]
    fn body_base64_variants() {
        let links = "trojan://secret@tr.example.net:443?security=tls#T\nvmess://bad-link-line\nsocks://203.0.113.5:1080#S\n";
        for payload in [
            b64(links),
            b64(links).trim_end_matches('=').to_string(),
            b64_url(links),
            b64_url(links).trim_end_matches('=').to_string(),
        ] {
            // Insert whitespace/newlines inside the base64 payload.
            let mut wrapped = String::new();
            for (i, ch) in payload.chars().enumerate() {
                if i > 0 && i % 20 == 0 {
                    wrapped.push('\n');
                }
                wrapped.push(ch);
            }
            let out = parse_subscription_text(&format!("  \n{wrapped}\n "));
            assert_eq!(out.len(), 3, "payload {payload}");
            assert!(out[0].is_ok());
            assert!(out[1].is_err());
            assert!(out[2].is_ok());
            assert_eq!(out[0].as_ref().unwrap().remarks, "T");
            assert_eq!(out[2].as_ref().unwrap().remarks, "S");
        }
    }

    #[test]
    fn body_wrapped_base64_error_cases() {
        assert!(matches!(
            parse_subscription_text("").as_slice(),
            [Err(LinkError::Empty)]
        ));
        assert!(matches!(
            parse_subscription_text("   \n\t ").as_slice(),
            [Err(LinkError::Empty)]
        ));
        assert!(matches!(
            parse_subscription_text("!!! not base64 or links !!!").as_slice(),
            [Err(LinkError::InvalidBase64(_))]
        ));
        // Base64 of plain garbage yields per-line parse errors.
        let out = parse_subscription_text(&b64("hello world\nnot a link"));
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|r| r.is_err()));
    }

    #[test]
    fn clash_yaml_basic_proxies() {
        let yaml = r#"
port: 7890
proxies:
  - name: "SS Node"
    type: ss
    server: ss.example.net
    port: 8388
    cipher: aes-256-gcm
    password: "ss pass"
    plugin: obfs
    plugin-opts:
      mode: http
      host: cdn.example.net
  - name: VLESS Reality
    type: vless
    server: 203.0.113.50
    port: 443
    uuid: 11111111-2222-3333-4444-555555555555
    network: tcp
    tls: true
    flow: xtls-rprx-vision
    servername: www.example.com
    client-fingerprint: chrome
    reality-opts:
      public-key: AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA
      short-id: 0123abcd
    alpn:
      - h2
      - http/1.1
  - name: VMess WS
    type: vmess
    server: vm.example.net
    port: 443
    uuid: 11111111-2222-3333-4444-555555555555
    alterId: 0
    cipher: auto
    tls: true
    network: ws
    ws-opts:
      path: /ws
      headers:
        Host: cdn.example.net
  - name: Trojan GRPC
    type: trojan
    server: tr.example.net
    port: 443
    password: secret
    sni: tr.example.net
    skip-cert-verify: true
    network: grpc
    grpc-opts:
      grpc-service-name: svc
  - {name: TUIC, type: tuic, server: tuic.example.net, port: 443, uuid: 11111111-2222-3333-4444-555555555555, password: secret, congestion-controller: bbr, udp-relay-mode: native, alpn: [h3], sni: tuic.example.net}
  - name: HY2
    type: hysteria2
    server: hy2.example.net
    port: 443
    password: secret
    obfs: salamander
    obfs-password: obfsp
    up: "100 Mbps"
    down: 200
    ports: "20000-30000"
    sni: hy2.example.net
  - name: WG
    type: wireguard
    server: wg.example.net
    port: 51820
    private-key: AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=
    public-key: AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=
    ip: 172.16.0.2/32
    mtu: 1420
    reserved: [1, 2, 3]
  - name: Socks
    type: socks5
    server: 203.0.113.60
    port: 1080
    username: u
    password: p
proxy-groups:
  - name: proxy
    type: select
    proxies:
      - SS Node
"#;
        let out = parse_subscription_text(yaml);
        assert_eq!(out.len(), 8, "{out:?}");
        let p = out[0].as_ref().unwrap();
        assert_eq!(p.protocol, Protocol::Shadowsocks);
        assert_eq!(p.remarks, "SS Node");
        assert_eq!(p.method.as_deref(), Some("aes-256-gcm"));
        assert_eq!(p.password.as_deref(), Some("ss pass"));
        assert_eq!(p.plugin.as_deref(), Some("obfs-local"));
        assert_eq!(
            p.plugin_opts.as_deref(),
            Some("obfs=http;obfs-host=cdn.example.net")
        );

        let v = out[1].as_ref().unwrap();
        assert_eq!(v.protocol, Protocol::Vless);
        assert_eq!(v.tls, TlsMode::Reality);
        assert_eq!(v.flow.as_deref(), Some("xtls-rprx-vision"));
        assert_eq!(v.sni.as_deref(), Some("www.example.com"));
        assert_eq!(v.fingerprint.as_deref(), Some("chrome"));
        assert_eq!(
            v.public_key.as_deref(),
            Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")
        );
        assert_eq!(v.short_id.as_deref(), Some("0123abcd"));
        assert_eq!(v.alpn, vec!["h2", "http/1.1"]);

        let vm = out[2].as_ref().unwrap();
        assert_eq!(vm.protocol, Protocol::Vmess);
        assert_eq!(vm.network, "ws");
        assert_eq!(vm.tls, TlsMode::Tls);
        assert_eq!(vm.path.as_deref(), Some("/ws"));
        assert_eq!(vm.host.as_deref(), Some("cdn.example.net"));
        assert_eq!(vm.encryption.as_deref(), Some("auto"));

        let tr = out[3].as_ref().unwrap();
        assert_eq!(tr.protocol, Protocol::Trojan);
        assert_eq!(tr.network, "grpc");
        assert_eq!(tr.service_name.as_deref(), Some("svc"));
        assert!(tr.allow_insecure);

        let tu = out[4].as_ref().unwrap();
        assert_eq!(tu.protocol, Protocol::Tuic);
        assert_eq!(tu.remarks, "TUIC");
        assert_eq!(tu.congestion_control.as_deref(), Some("bbr"));
        assert_eq!(tu.udp_relay_mode.as_deref(), Some("native"));
        assert_eq!(tu.alpn, vec!["h3"]);

        let hy = out[5].as_ref().unwrap();
        assert_eq!(hy.protocol, Protocol::Hysteria2);
        assert_eq!(hy.obfs.as_deref(), Some("salamander"));
        assert_eq!(hy.obfs_password.as_deref(), Some("obfsp"));
        assert_eq!(hy.up_mbps, Some(100));
        assert_eq!(hy.down_mbps, Some(200));
        assert_eq!(hy.ports.as_deref(), Some("20000-30000"));

        let wg = out[6].as_ref().unwrap();
        assert_eq!(wg.protocol, Protocol::WireGuard);
        assert_eq!(wg.local_address, vec!["172.16.0.2/32"]);
        assert_eq!(wg.reserved, vec![1, 2, 3]);
        assert_eq!(wg.mtu, Some(1420));

        let so = out[7].as_ref().unwrap();
        assert_eq!(so.protocol, Protocol::Socks);
        assert_eq!(so.username.as_deref(), Some("u"));
        assert_eq!(so.password.as_deref(), Some("p"));
        assert_eq!(so.raw_link, None);
        assert_eq!(so.id, so.compute_id());
    }

    #[test]
    fn clash_yaml_error_entries_are_per_item() {
        let yaml = r#"
proxies:
  - name: Good
    type: trojan
    server: ok.example.net
    port: 443
    password: secret
  - name: NoServer
    type: trojan
    port: 443
    password: secret
  - name: BadPort
    type: ss
    server: x.example.net
    port: nope
    cipher: aes-256-gcm
    password: secret
  - name: Unknown
    type: snell
    server: x.example.net
    port: 443
"#;
        let out = parse_subscription_text(yaml);
        assert_eq!(out.len(), 4);
        assert!(out[0].is_ok());
        assert!(matches!(out[1], Err(LinkError::MissingField("address"))));
        assert!(matches!(out[2], Err(LinkError::InvalidPort(_))));
        assert!(matches!(out[3], Err(LinkError::UnsupportedFormat(_))));
    }

    #[test]
    fn clash_yaml_no_proxies_or_inline() {
        let out = parse_subscription_text("proxies:\n");
        assert!(matches!(
            out.as_slice(),
            [Err(LinkError::UnsupportedFormat(_))]
        ));
        let out = parse_subscription_text("proxies: []\n");
        assert!(matches!(
            out.as_slice(),
            [Err(LinkError::UnsupportedFormat(_))]
        ));
        let out = parse_subscription_text(
            "proxies: [{name: Inline, type: trojan, server: in.example.net, port: 443, password: p}]\n",
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].as_ref().unwrap().remarks, "Inline");
    }

    #[test]
    fn base64_encoded_clash_yaml_is_detected() {
        let yaml = "proxies:\n  - {name: Enc, type: trojan, server: enc.example.net, port: 443, password: p}\n";
        let out = parse_subscription_text(&b64(yaml));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].as_ref().unwrap().remarks, "Enc");
    }

    #[test]
    fn fetch_rejects_invalid_urls_without_network() {
        assert!(matches!(
            fetch_subscription("not a url", "ua"),
            Err(SubError::InvalidUrl(_))
        ));
        assert!(matches!(
            fetch_subscription("ftp://example.com/sub", "ua"),
            Err(SubError::InvalidUrl(_))
        ));
        assert!(matches!(
            fetch_subscription("http://", "ua"),
            Err(SubError::InvalidUrl(_))
        ));
    }

    #[test]
    fn url_list_parsing_and_subscription_all_urls() {
        let urls = parse_subscription_url_list(
            "https://a.example/1, https://b.example/2\nhttps://a.example/1\r\nhttps://c.example/3",
        );
        assert_eq!(
            urls,
            vec![
                "https://a.example/1",
                "https://b.example/2",
                "https://c.example/3"
            ]
        );
        let mut sub = crate::model::Subscription::remote("S", "https://a.example/1");
        sub.extra_urls = vec![
            "https://b.example/2".into(),
            "https://c.example/3,https://d.example/4".into(),
        ];
        assert_eq!(sub.all_urls().len(), 4);
        assert_eq!(
            sub.urls_text(),
            "https://a.example/1\nhttps://b.example/2\nhttps://c.example/3\nhttps://d.example/4"
        );
        let local = crate::model::Subscription::local("Local");
        assert!(local.all_urls().is_empty());
        assert!(parse_and_validate_urls("ftp://bad, https://ok.example").is_err());
        assert!(parse_and_validate_urls("  , \n ").is_err());
        assert_eq!(
            parse_and_validate_urls("https://ok.example/a, https://ok2.example/b").unwrap(),
            vec!["https://ok.example/a", "https://ok2.example/b"]
        );
    }

    #[test]
    fn headers_json_validation_and_override_pairs() {
        assert!(parse_extra_headers_json("").unwrap().is_empty());
        let pairs = parse_extra_headers_json(
            r#"{"X-Token":"abc","User-Agent":"UA/2","X-Count":3,"X-Flag":true}"#,
        )
        .unwrap();
        assert!(pairs.contains(&("X-Token".into(), "abc".into())));
        assert!(pairs.contains(&("User-Agent".into(), "UA/2".into())));
        assert!(pairs.contains(&("X-Count".into(), "3".into())));
        assert!(pairs.contains(&("X-Flag".into(), "true".into())));
        assert!(parse_extra_headers_json("[1,2]").is_err());
        assert!(parse_extra_headers_json("{not json").is_err());
        assert!(parse_extra_headers_json(r#"{"Bad Name":"x"}"#).is_err());
        assert!(parse_extra_headers_json(r#"{"X-Test":{"nested":1}}"#).is_err());
        assert!(parse_extra_headers_json(r#"{"X-Test":"line\r\nbreak"}"#).is_err());
    }

    #[test]
    fn convert_target_and_url_construction() {
        assert_eq!(normalize_convert_target("").unwrap(), "");
        assert_eq!(normalize_convert_target("v2rayN").unwrap(), "v2ray");
        assert_eq!(normalize_convert_target("Clash").unwrap(), "clash");
        assert_eq!(normalize_convert_target("sing-box").unwrap(), "singbox");
        assert!(normalize_convert_target("unknown").is_err());

        let url = build_convert_url(
            "https://sub.example.net/sub?url={0}",
            "clash",
            "https://origin.example.net/link?token=1",
        )
        .unwrap();
        assert_eq!(
            url,
            "https://sub.example.net/sub?url=https%3A%2F%2Forigin.example.net%2Flink%3Ftoken%3D1&target=clash"
        );
        // Existing target= in template is respected.
        let url = build_convert_url(
            "https://sub.example.net/sub?target=singbox&url={0}",
            "clash",
            "https://origin.example.net/link",
        )
        .unwrap();
        assert!(url.contains("target=singbox") && !url.contains("target=clash"));
        // Plain service URL without placeholder gets url= appended.
        let url = build_convert_url(
            "https://sub.example.net/sub",
            "v2ray",
            "https://origin.example.net/link",
        )
        .unwrap();
        assert_eq!(
            url,
            "https://sub.example.net/sub?url=https%3A%2F%2Forigin.example.net%2Flink&target=v2ray"
        );
        // No target => no target param.
        let url = build_convert_url(
            "https://sub.example.net/sub?url={0}",
            "",
            "https://origin.example.net/link",
        )
        .unwrap();
        assert!(!url.contains("target="));
        assert!(build_convert_url("", "clash", "https://origin.example.net/link").is_err());
        assert!(build_convert_url("ftp://sub.example.net/sub", "clash", "https://origin.example.net/link").is_err());
        assert!(validate_convert_service_url("").is_ok());
        assert!(validate_convert_service_url("https://sub.example.net/sub?url={0}").is_ok());
        assert!(validate_convert_service_url("not a url").is_err());
        assert!(validate_convert_service_url("ftp://sub.example.net/sub").is_err());
    }

    #[test]
    fn old_subscription_json_loads_with_new_defaults() {
        let old = r#"{
            "id": "s-old",
            "name": "Legacy",
            "url": "https://legacy.example/sub",
            "kind": "remote",
            "enabled": true,
            "sort": 2
        }"#;
        let sub: crate::model::Subscription = serde_json::from_str(old).unwrap();
        assert_eq!(sub.name, "Legacy");
        assert!(sub.extra_urls.is_empty());
        assert!(sub.user_agent.is_empty());
        assert!(sub.filter.is_empty());
        assert!(sub.convert_target.is_empty());
        assert!(sub.memo.is_empty());
        assert!(sub.headers_json.is_empty());
        assert_eq!(sub.pre_resolve_domains, None);
        assert!(!sub.collapsed);
        assert_eq!(sub.all_urls(), vec!["https://legacy.example/sub"]);
        assert!(sub.effective_pre_resolve(true));
        assert!(!sub.effective_pre_resolve(false));
        let custom = crate::model::Subscription {
            pre_resolve_domains: Some(false),
            ..sub
        };
        assert!(!custom.effective_pre_resolve(true));
    }
}
