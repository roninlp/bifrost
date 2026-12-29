//! Explicit exit-IP / geolocation lookup via a configurable IP API URL.
//!
//! Lookups only run when the user explicitly asks for one; nothing calls this
//! automatically. The response parser accepts the common ipinfo / ip-api /
//! ip.sb JSON shapes so users can keep their preferred provider URL.

use crate::model::IpInfo;
use serde_json::Value;
use std::time::Duration;

fn first_text(obj: &Value, keys: &[&str]) -> String {
    for key in keys {
        let v = obj.get(*key);
        let s = match v {
            Some(Value::String(s)) => s.trim().to_string(),
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::Object(inner)) => {
                // e.g. `"asn": {"asn": 123, "name": "..."}` or `"country": {...}`
                first_text(&Value::Object(inner.clone()), &["id", "number", "name", "code", "iso_code", "value"])
            }
            _ => String::new(),
        };
        if !s.is_empty() {
            return s;
        }
    }
    String::new()
}

/// Parse an IP API JSON response into the compact [`IpInfo`] shape.
pub fn parse_ip_info_response(body: &str) -> Result<IpInfo, String> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Err("empty IP API response".to_string());
    }
    let value: Value = serde_json::from_str(trimmed).map_err(|e| format!("invalid JSON: {e}"))?;
    let obj = value
        .as_object()
        .ok_or_else(|| "IP API response must be a JSON object".to_string())?;
    if let Some(status) = obj.get("status").and_then(Value::as_str)
        && status.eq_ignore_ascii_case("fail")
    {
        let msg = first_text(&value, &["message", "msg"]);
        return Err(if msg.is_empty() {
            "IP API returned fail".to_string()
        } else {
            msg
        });
    }
    let ip = first_text(&value, &["ip", "query", "origin", "address"]);
    let country = first_text(&value, &["country_name", "country", "countryCode", "country_code", "country_code2"]);
    let mut asn = first_text(&value, &["asn", "as", "org", "organization", "isp"]);
    if asn.is_empty() {
        if let Some(conn) = obj.get("connection").and_then(Value::as_object) {
            let asn_num = conn
                .get("asn")
                .and_then(Value::as_u64)
                .map(|n| format!("AS{n}"))
                .unwrap_or_default();
            let org = conn
                .get("org")
                .or_else(|| conn.get("isp"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            asn = match (asn_num.is_empty(), org.is_empty()) {
                (false, false) => format!("{asn_num} {org}"),
                (false, true) => asn_num,
                (true, false) => org,
                (true, true) => String::new(),
            };
        }
    }
    if ip.is_empty() && country.is_empty() && asn.is_empty() {
        return Err("IP API response had no ip/country/asn fields".to_string());
    }
    Ok(IpInfo { ip, country, asn })
}

fn validate_api_url(url: &str) -> Result<reqwest::Url, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("IP API URL is not configured".to_string());
    }
    let parsed = reqwest::Url::parse(trimmed).map_err(|e| format!("invalid IP API URL: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err("IP API URL must be http(s) with a host".to_string());
    }
    Ok(parsed)
}

/// Perform an explicit blocking IP info lookup.
///
/// When `proxy_url` is `Some` (for example `http://127.0.0.1:20808`) the
/// request is sent through that proxy so it reports the active connection's
/// exit IP. System proxy environment variables are ignored.
pub fn fetch_ip_info(api_url: &str, proxy_url: Option<&str>) -> Result<IpInfo, String> {
    let _ = validate_api_url(api_url)?;
    let mut builder = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(6))
        .redirect(reqwest::redirect::Policy::limited(3));
    if let Some(proxy) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
        let p = reqwest::Proxy::all(proxy).map_err(|e| format!("invalid proxy URL: {e}"))?;
        builder = builder.proxy(p);
    }
    let client = builder
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;
    let resp = client
        .get(api_url.trim())
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .map_err(|e| {
            if e.is_timeout() {
                "IP lookup timed out".to_string()
            } else {
                format!("IP lookup failed: {}", e.without_url())
            }
        })?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("IP API returned HTTP {}", status.as_u16()));
    }
    let body = resp
        .text()
        .map_err(|e| format!("could not read IP API response: {e}"))?;
    parse_ip_info_response(&body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn parses_common_provider_shapes() {
        let ipinfo = parse_ip_info_response(
            r#"{"ip":"203.0.113.7","city":"Test","country":"US","org":"AS64500 Example Net"}"#,
        )
        .unwrap();
        assert_eq!(ipinfo.ip, "203.0.113.7");
        assert_eq!(ipinfo.country, "US");
        assert_eq!(ipinfo.asn, "AS64500 Example Net");
        assert!(ipinfo.summary().contains("203.0.113.7"));

        let ipapi = parse_ip_info_response(
            r#"{"status":"success","query":"198.51.100.9","country":"Germany","countryCode":"DE","as":"AS64501 Test ISP"}"#,
        )
        .unwrap();
        assert_eq!(ipapi.ip, "198.51.100.9");
        assert_eq!(ipapi.country, "Germany");
        assert_eq!(ipapi.asn, "AS64501 Test ISP");

        let nested = parse_ip_info_response(
            r#"{"ip":"192.0.2.1","country_code":"JP","connection":{"asn":64502,"org":"Example"}}"#,
        )
        .unwrap();
        assert_eq!(nested.country, "JP");
        assert_eq!(nested.asn, "AS64502 Example");

        assert!(parse_ip_info_response(r#"{"status":"fail","message":"reserved range"}"#).is_err());
        assert!(parse_ip_info_response("not json").is_err());
        assert!(parse_ip_info_response("{}").is_err());
    }

    #[test]
    fn mock_lookup_returns_parsed_info() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                let body = r#"{"ip":"203.0.113.44","country":"NL","asn":"AS64503 Mock"}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        let info = fetch_ip_info(&format!("http://{addr}/json"), None).unwrap();
        assert_eq!(info.ip, "203.0.113.44");
        assert_eq!(info.country, "NL");
        assert_eq!(info.asn, "AS64503 Mock");
        handle.join().unwrap();

        assert!(fetch_ip_info("file:///etc/passwd", None).is_err());
        assert!(fetch_ip_info("", None).is_err());
    }
}
