//! Measurement helpers for 3.7 testing: UDP delay target parsing, direct and
//! SOCKS5-relayed UDP probes, and download speed measurement.
//!
//! Everything here is independent of the live engine and has no UI dependency;
//! tests exercise the helpers against local mock HTTP/UDP/SOCKS5 servers so the
//! default test suite never touches external networks.

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

/// UDP probe payload/validation kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UdpProbeKind {
    /// Standard NTP client request (48 bytes) expecting an NTP server reply.
    Ntp,
    /// Generic datagram probe; any non-empty reply counts as reachable.
    Echo,
}

impl UdpProbeKind {
    pub fn tag(self) -> &'static str {
        match self {
            UdpProbeKind::Ntp => "ntp",
            UdpProbeKind::Echo => "echo",
        }
    }
}

/// Parsed UDP test target (`UdpTestTarget` in settings).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UdpTarget {
    pub host: String,
    pub port: u16,
    pub kind: UdpProbeKind,
    pub raw: String,
}

/// Parse a UDP test target.
///
/// Accepted forms:
/// - `ntp:host` / `ntp:[ipv6]` (NTP on port 123)
/// - `ntp:host:port` / `ntp:[ipv6]:port`
/// - `host:port` (generic/echo probe)
/// - `[ipv6]:port`
///
/// Empty hosts, whitespace, missing/zero ports and invalid brackets are
/// rejected with a readable error.
pub fn parse_udp_target(input: &str) -> Result<UdpTarget, String> {
    let raw = input.trim();
    if raw.is_empty() {
        return Err("Enter a UDP test target, for example ntp:pool.ntp.org".to_string());
    }
    if raw.chars().any(char::is_whitespace) {
        return Err("UDP test target cannot contain spaces".to_string());
    }
    let (kind, rest) = if let Some(rest) = raw.strip_prefix("ntp:") {
        (UdpProbeKind::Ntp, rest)
    } else if let Some(rest) = raw.strip_prefix("udp:") {
        (UdpProbeKind::Echo, rest)
    } else {
        (UdpProbeKind::Echo, raw)
    };
    let rest = rest.trim();
    if rest.is_empty() {
        return Err("UDP test target is missing a host".to_string());
    }

    let (host, port) = if let Some(after_open) = rest.strip_prefix('[') {
        let Some(close) = after_open.find(']') else {
            return Err("UDP test target has an unterminated IPv6 bracket".to_string());
        };
        let host = after_open[..close].trim();
        let tail = &after_open[close + 1..];
        if host.is_empty() {
            return Err("UDP test target is missing a host".to_string());
        }
        let port = if let Some(p) = tail.strip_prefix(':') {
            parse_port(p)?
        } else if tail.is_empty() {
            if kind == UdpProbeKind::Ntp {
                123
            } else {
                return Err("UDP test target needs a port (host:port)".to_string());
            }
        } else {
            return Err("UDP test target has unexpected characters after ']'".to_string());
        };
        (host.to_string(), port)
    } else {
        let colons = rest.matches(':').count();
        if colons == 0 {
            if kind == UdpProbeKind::Ntp {
                (rest.to_string(), 123)
            } else {
                return Err("UDP test target needs a port (host:port)".to_string());
            }
        } else if colons == 1 {
            let (host, port) = rest.split_once(':').unwrap();
            let host = host.trim();
            if host.is_empty() {
                return Err("UDP test target is missing a host".to_string());
            }
            (host.to_string(), parse_port(port)?)
        } else if kind == UdpProbeKind::Ntp
            && rest.parse::<IpAddr>().is_ok()
        {
            // Bare IPv6 literal with an NTP prefix.
            (rest.to_string(), 123)
        } else {
            return Err("Wrap IPv6 addresses in brackets, for example [::1]:123".to_string());
        }
    };
    if host.is_empty() || host.chars().any(char::is_whitespace) {
        return Err("UDP test target has an invalid host".to_string());
    }
    Ok(UdpTarget {
        host,
        port,
        kind,
        raw: raw.to_string(),
    })
}

fn parse_port(text: &str) -> Result<u16, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("UDP test target is missing a port".to_string());
    }
    let port: u16 = trimmed
        .parse()
        .map_err(|_| "UDP test port must be a number between 1 and 65535".to_string())?;
    if port == 0 {
        return Err("UDP test port must be between 1 and 65535".to_string());
    }
    Ok(port)
}

/// A measured download speed result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeedSample {
    /// Download rate in bytes per second.
    pub bytes_per_sec: u64,
    /// Bytes actually transferred.
    pub bytes: u64,
    /// Wall-clock duration of the request/body read.
    pub elapsed_ms: u64,
}

impl SpeedSample {
    /// Convenience: bits per second.
    pub fn bits_per_sec(&self) -> u64 {
        self.bytes_per_sec.saturating_mul(8)
    }
}

/// Build an NTP v4 client request packet.
pub fn ntp_request() -> [u8; 48] {
    let mut packet = [0u8; 48];
    // LI = 0, VN = 4, Mode = 3 (client).
    packet[0] = 0x23;
    packet
}

/// Validate a payload received for `kind`.
fn valid_udp_response(kind: UdpProbeKind, payload: &[u8]) -> bool {
    match kind {
        UdpProbeKind::Ntp => {
            payload.len() >= 48 && matches!(payload[0] & 0x07, 4 | 5)
        }
        UdpProbeKind::Echo => !payload.is_empty(),
    }
}

fn probe_payload(kind: UdpProbeKind) -> Vec<u8> {
    match kind {
        UdpProbeKind::Ntp => ntp_request().to_vec(),
        UdpProbeKind::Echo => b"bifrost-udp-probe".to_vec(),
    }
}

fn classify_io_error(e: &io::Error) -> &'static str {
    match e.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "timeout",
        io::ErrorKind::ConnectionRefused => "refused",
        _ => "failed",
    }
}

fn resolve_addr(host: &str, port: u16) -> Result<SocketAddr, String> {
    let addrs: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|_| "dns".to_string())?
        .collect();
    addrs
        .into_iter()
        .next()
        .ok_or_else(|| "dns".to_string())
}

fn remaining(deadline: Instant) -> Result<Duration, String> {
    let now = Instant::now();
    if now >= deadline {
        Err("timeout".to_string())
    } else {
        Ok(deadline - now)
    }
}

/// Send a UDP probe directly to `target` and measure the round trip.
///
/// Used by unit tests and available as a diagnostic helper; the per-profile
/// backend test routes through the SOCKS5 helper instead.
pub fn direct_udp_probe(target: &UdpTarget, timeout: Duration) -> Result<u32, String> {
    let addr = resolve_addr(&target.host, target.port)?;
    let socket = UdpSocket::bind(("0.0.0.0", 0)).map_err(|e| classify_io_error(&e).to_string())?;
    socket.connect(addr).map_err(|e| classify_io_error(&e).to_string())?;
    let deadline = Instant::now() + timeout;
    socket
        .set_write_timeout(Some(remaining(deadline)?))
        .map_err(|e| classify_io_error(&e).to_string())?;
    let payload = probe_payload(target.kind);
    let started = Instant::now();
    socket
        .send(&payload)
        .map_err(|e| classify_io_error(&e).to_string())?;
    socket
        .set_read_timeout(Some(remaining(deadline)?))
        .map_err(|e| classify_io_error(&e).to_string())?;
    let mut buf = [0u8; 1500];
    let n = socket
        .recv(&mut buf)
        .map_err(|e| classify_io_error(&e).to_string())?;
    if !valid_udp_response(target.kind, &buf[..n]) {
        return Err("failed".to_string());
    }
    let ms = started.elapsed().as_millis().max(1) as u32;
    Ok(ms)
}

fn encode_socks_addr(host: &str, port: u16) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    if let Ok(v4) = host.parse::<Ipv4Addr>() {
        out.push(0x01);
        out.extend_from_slice(&v4.octets());
    } else if let Ok(v6) = host.parse::<Ipv6Addr>() {
        out.push(0x04);
        out.extend_from_slice(&v6.octets());
    } else {
        if host.len() > 255 {
            return Err("target host too long".to_string());
        }
        out.push(0x03);
        out.push(host.len() as u8);
        out.extend_from_slice(host.as_bytes());
    }
    out.extend_from_slice(&port.to_be_bytes());
    Ok(out)
}

fn read_socks_addr(stream: &mut TcpStream, atyp: u8) -> Result<(Option<IpAddr>, u16), String> {
    let mut ip: Option<IpAddr> = None;
    match atyp {
        0x01 => {
            let mut b = [0u8; 4];
            stream.read_exact(&mut b).map_err(|_| "failed".to_string())?;
            ip = Some(IpAddr::V4(Ipv4Addr::from(b)));
        }
        0x04 => {
            let mut b = [0u8; 16];
            stream.read_exact(&mut b).map_err(|_| "failed".to_string())?;
            ip = Some(IpAddr::V6(Ipv6Addr::from(b)));
        }
        0x03 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len).map_err(|_| "failed".to_string())?;
            let mut host = vec![0u8; len[0] as usize];
            stream.read_exact(&mut host).map_err(|_| "failed".to_string())?;
        }
        _ => return Err("failed".to_string()),
    }
    let mut port = [0u8; 2];
    stream.read_exact(&mut port).map_err(|_| "failed".to_string())?;
    Ok((ip, u16::from_be_bytes(port)))
}

/// Send a UDP probe through a SOCKS5 proxy's UDP ASSOCIATE relay and measure
/// the round-trip delay. `proxy_addr` is the local mixed/SOCKS5 endpoint
/// (for example `127.0.0.1:20808`).
pub fn socks5_udp_probe(
    proxy_addr: &str,
    target: &UdpTarget,
    timeout: Duration,
) -> Result<u32, String> {
    let proxy = resolve_addr_split(proxy_addr)?;
    let deadline = Instant::now() + timeout;
    let mut stream =
        TcpStream::connect_timeout(&proxy, remaining(deadline)?).map_err(|e| {
            let msg = classify_io_error(&e);
            if e.kind() == io::ErrorKind::TimedOut {
                msg.to_string()
            } else {
                msg.to_string()
            }
        })?;
    let _ = stream.set_read_timeout(Some(remaining(deadline)?));
    let _ = stream.set_write_timeout(Some(remaining(deadline)?));

    // Greeting: SOCKS5, one method, no authentication.
    stream
        .write_all(&[0x05, 0x01, 0x00])
        .map_err(|e| classify_io_error(&e).to_string())?;
    let mut greeting = [0u8; 2];
    stream
        .read_exact(&mut greeting)
        .map_err(|e| classify_io_error(&e).to_string())?;
    if greeting != [0x05, 0x00] {
        return Err("failed".to_string());
    }

    // UDP ASSOCIATE with unspecified bind address.
    stream
        .write_all(&[0x05, 0x03, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
        .map_err(|e| classify_io_error(&e).to_string())?;
    let mut head = [0u8; 4];
    stream
        .read_exact(&mut head)
        .map_err(|e| classify_io_error(&e).to_string())?;
    if head[0] != 0x05 || head[1] != 0x00 {
        return Err("failed".to_string());
    }
    let (relay_ip, relay_port) = read_socks_addr(&mut stream, head[3])?;
    let relay_ip = match relay_ip {
        Some(IpAddr::V4(v4)) if v4.is_unspecified() => proxy.ip(),
        Some(IpAddr::V6(v6)) if v6.is_unspecified() => proxy.ip(),
        Some(ip) => ip,
        None => proxy.ip(),
    };
    let relay = SocketAddr::new(relay_ip, relay_port);

    let socket = UdpSocket::bind(("0.0.0.0", 0)).map_err(|e| classify_io_error(&e).to_string())?;
    socket.connect(relay).map_err(|e| classify_io_error(&e).to_string())?;

    let mut datagram = vec![0x00, 0x00, 0x00];
    datagram.extend_from_slice(&encode_socks_addr(&target.host, target.port)?);
    datagram.extend_from_slice(&probe_payload(target.kind));

    let started = Instant::now();
    socket
        .set_write_timeout(Some(remaining(deadline)?))
        .map_err(|e| classify_io_error(&e).to_string())?;
    socket
        .send(&datagram)
        .map_err(|e| classify_io_error(&e).to_string())?;
    socket
        .set_read_timeout(Some(remaining(deadline)?))
        .map_err(|e| classify_io_error(&e).to_string())?;
    let mut buf = [0u8; 1600];
    let n = socket
        .recv(&mut buf)
        .map_err(|e| classify_io_error(&e).to_string())?;
    // Strip the SOCKS5 UDP response header.
    if n < 4 || buf[0] != 0 || buf[1] != 0 || buf[2] != 0 {
        return Err("failed".to_string());
    }
    let header_len = match buf[3] {
        0x01 => 4 + 4 + 2,
        0x04 => 4 + 16 + 2,
        0x03 => {
            if n < 5 {
                return Err("failed".to_string());
            }
            4 + 1 + buf[4] as usize + 2
        }
        _ => return Err("failed".to_string()),
    };
    if n <= header_len {
        return Err("failed".to_string());
    }
    let payload = &buf[header_len..n];
    if !valid_udp_response(target.kind, payload) {
        return Err("failed".to_string());
    }
    let ms = started.elapsed().as_millis().max(1) as u32;
    drop(stream);
    Ok(ms)
}

fn resolve_addr_split(addr: &str) -> Result<SocketAddr, String> {
    let trimmed = addr.trim();
    if let Ok(sa) = trimmed.parse::<SocketAddr>() {
        return Ok(sa);
    }
    trimmed
        .to_socket_addrs()
        .map_err(|_| "failed".to_string())?
        .next()
        .ok_or_else(|| "failed".to_string())
}

/// Measure download speed by GETting `url`, optionally through `proxy_url`, and
/// reading at most `max_bytes` (0 = until EOF). `timeout` covers the whole
/// request including reading the body; a timeout before completion is reported
/// as `"timeout"`.
pub fn measure_download_speed(
    proxy_url: Option<&str>,
    url: &str,
    timeout: Duration,
    max_bytes: u64,
) -> Result<SpeedSample, String> {
    let mut builder = reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout);
    if let Some(proxy_url) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
        let proxy = reqwest::Proxy::all(proxy_url).map_err(|_| "failed".to_string())?;
        builder = builder.proxy(proxy);
    }
    let client = builder.build().map_err(|_| "failed".to_string())?;
    let started = Instant::now();
    let deadline = started + timeout;
    let mut response = match client.get(url).send() {
        Ok(r) => r,
        Err(e) => {
            if e.is_timeout() || Instant::now() >= deadline {
                return Err("timeout".to_string());
            }
            return Err("failed".to_string());
        }
    };
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    let mut bytes: u64 = 0;
    let mut buf = [0u8; 16 * 1024];
    loop {
        if Instant::now() >= deadline {
            return Err("timeout".to_string());
        }
        if max_bytes > 0 && bytes >= max_bytes {
            break;
        }
        let want = if max_bytes > 0 {
            buf.len().min((max_bytes - bytes) as usize)
        } else {
            buf.len()
        };
        let n = match response.read(&mut buf[..want]) {
            Ok(n) => n,
            Err(e) => {
                if e.kind() == io::ErrorKind::TimedOut
                    || e.kind() == io::ErrorKind::WouldBlock
                    || Instant::now() >= deadline
                {
                    return Err("timeout".to_string());
                }
                return Err("failed".to_string());
            }
        };
        if n == 0 {
            break;
        }
        bytes += n as u64;
    }
    if bytes == 0 {
        return Err("failed".to_string());
    }
    let elapsed = started.elapsed();
    let elapsed_ms = (elapsed.as_millis().max(1)) as u64;
    let bytes_per_sec = ((bytes as f64) * 1000.0 / elapsed_ms as f64).round() as u64;
    Ok(SpeedSample {
        bytes_per_sec: bytes_per_sec.max(1),
        bytes,
        elapsed_ms,
    })
}

/// Convert a page-size setting in kilobytes into bytes, clamping to a sane
/// non-zero range (1 KB .. 64 MB).
pub fn page_size_bytes_from_kb(kb: u32) -> u64 {
    let kb = if kb == 0 { 1024 } else { kb.clamp(1, 65_536) };
    kb as u64 * 1024
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn udp_target_parsing_accepts_common_forms() {
        let ntp = parse_udp_target("ntp:pool.ntp.org").unwrap();
        assert_eq!(ntp.host, "pool.ntp.org");
        assert_eq!(ntp.port, 123);
        assert_eq!(ntp.kind, UdpProbeKind::Ntp);

        let ntp_explicit = parse_udp_target("ntp:127.0.0.1:12345").unwrap();
        assert_eq!(ntp_explicit.host, "127.0.0.1");
        assert_eq!(ntp_explicit.port, 12345);
        assert_eq!(ntp_explicit.kind, UdpProbeKind::Ntp);

        let plain = parse_udp_target("203.0.113.5:5353").unwrap();
        assert_eq!(plain.host, "203.0.113.5");
        assert_eq!(plain.port, 5353);
        assert_eq!(plain.kind, UdpProbeKind::Echo);

        let v6 = parse_udp_target("[2001:db8::1]:443").unwrap();
        assert_eq!(v6.host, "2001:db8::1");
        assert_eq!(v6.port, 443);

        let udp_prefixed = parse_udp_target("udp:127.0.0.1:9000").unwrap();
        assert_eq!(udp_prefixed.kind, UdpProbeKind::Echo);
        assert_eq!(udp_prefixed.port, 9000);

        assert!(parse_udp_target("").is_err());
        assert!(parse_udp_target("pool.ntp.org").is_err());
        assert!(parse_udp_target("host:0").is_err());
        assert!(parse_udp_target("host:notaport").is_err());
        assert!(parse_udp_target("ntp:").is_err());
        assert!(parse_udp_target("bad host:123").is_err());
        assert!(parse_udp_target("[::1").is_err());
    }

    fn mock_udp_responder(kind: UdpProbeKind) -> (SocketAddr, Arc<AtomicBool>) {
        let socket = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        let addr = socket.local_addr().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        thread::spawn(move || {
            let mut buf = [0u8; 2048];
            while !stop2.load(Ordering::SeqCst) {
                match socket.recv_from(&mut buf) {
                    Ok((n, from)) => {
                        let reply: Vec<u8> = match kind {
                            UdpProbeKind::Ntp => {
                                if n >= 48 && buf[0] == 0x23 {
                                    let mut resp = vec![0u8; 48];
                                    resp[0] = 0x24; // LI=0, VN=4, Mode=4 (server)
                                    resp
                                } else {
                                    continue;
                                }
                            }
                            UdpProbeKind::Echo => buf[..n].to_vec(),
                        };
                        let _ = socket.send_to(&reply, from);
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                        ) => {}
                    Err(_) => break,
                }
            }
        });
        (addr, stop)
    }

    #[test]
    fn direct_udp_probe_measures_ntp_and_echo() {
        let (ntp_addr, stop) = mock_udp_responder(UdpProbeKind::Ntp);
        let target = parse_udp_target(&format!("ntp:{}:{}", ntp_addr.ip(), ntp_addr.port())).unwrap();
        let ms = direct_udp_probe(&target, Duration::from_secs(1)).unwrap();
        assert!(ms >= 1);
        stop.store(true, Ordering::SeqCst);

        let (echo_addr, stop) = mock_udp_responder(UdpProbeKind::Echo);
        let target = UdpTarget {
            host: echo_addr.ip().to_string(),
            port: echo_addr.port(),
            kind: UdpProbeKind::Echo,
            raw: echo_addr.to_string(),
        };
        let ms = direct_udp_probe(&target, Duration::from_secs(1)).unwrap();
        assert!(ms >= 1);
        stop.store(true, Ordering::SeqCst);
    }

    #[test]
    fn direct_udp_probe_reports_timeout_and_invalid_reply() {
        // Bind a socket that never replies.
        let silent = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        let addr = silent.local_addr().unwrap();
        let target = UdpTarget {
            host: addr.ip().to_string(),
            port: addr.port(),
            kind: UdpProbeKind::Echo,
            raw: addr.to_string(),
        };
        assert_eq!(
            direct_udp_probe(&target, Duration::from_millis(120)).unwrap_err(),
            "timeout"
        );

        // A responder returning garbage fails NTP validation.
        let responder = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        let raddr = responder.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let handle = thread::spawn(move || {
            let mut buf = [0u8; 128];
            let _ = responder.set_read_timeout(Some(Duration::from_millis(100)));
            while !stop2.load(Ordering::SeqCst) {
                if let Ok((_, from)) = responder.recv_from(&mut buf) {
                    let _ = responder.send_to(b"short", from);
                }
            }
        });
        let target = UdpTarget {
            host: raddr.ip().to_string(),
            port: raddr.port(),
            kind: UdpProbeKind::Ntp,
            raw: raddr.to_string(),
        };
        assert_eq!(
            direct_udp_probe(&target, Duration::from_millis(500)).unwrap_err(),
            "failed"
        );
        stop.store(true, Ordering::SeqCst);
        let _ = handle.join();
    }

    /// Minimal SOCKS5 UDP ASSOCIATE server for testing the client helper.
    fn mock_socks5_udp(kind: UdpProbeKind) -> (SocketAddr, Arc<AtomicBool>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let listen_addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        thread::spawn(move || {
            while !stop2.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                        let mut greeting = [0u8; 3];
                        if stream.read_exact(&mut greeting).is_err() {
                            continue;
                        }
                        let _ = stream.write_all(&[0x05, 0x00]);
                        let mut req = [0u8; 10];
                        if stream.read_exact(&mut req).is_err() {
                            continue;
                        }
                        let relay = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
                        let relay_addr = relay.local_addr().unwrap();
                        let mut reply = vec![0x05, 0x00, 0x00, 0x01];
                        if let IpAddr::V4(v4) = relay_addr.ip() {
                            reply.extend_from_slice(&v4.octets());
                        }
                        reply.extend_from_slice(&relay_addr.port().to_be_bytes());
                        if stream.write_all(&reply).is_err() {
                            continue;
                        }
                        let _ = relay.set_read_timeout(Some(Duration::from_millis(500)));
                        let mut buf = [0u8; 2048];
                        if let Ok((n, from)) = relay.recv_from(&mut buf) {
                            // Consume SOCKS header: RSV(2) FRAG(1) ATYP(1) ...
                            if n > 10 {
                                let header_len = match buf[3] {
                                    0x01 => 10,
                                    0x04 => 22,
                                    0x03 => 7 + buf[4] as usize,
                                    _ => 0,
                                };
                                if header_len > 0 && n > header_len {
                                    let payload = &buf[header_len..n];
                                    let response: Vec<u8> = match kind {
                                        UdpProbeKind::Ntp => {
                                            if payload.len() >= 48 && payload[0] == 0x23 {
                                                let mut resp = vec![0u8; 48];
                                                resp[0] = 0x24;
                                                resp
                                            } else {
                                                continue;
                                            }
                                        }
                                        UdpProbeKind::Echo => payload.to_vec(),
                                    };
                                    let mut out =
                                        vec![0x00, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0];
                                    out.extend_from_slice(&response);
                                    let _ = relay.send_to(&out, from);
                                    // Keep control connection open a moment so recv completes.
                                    thread::sleep(Duration::from_millis(30));
                                }
                            }
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        (listen_addr, stop)
    }

    #[test]
    fn socks5_udp_probe_roundtrip_with_mock_proxy() {
        let (proxy_addr, stop) = mock_socks5_udp(UdpProbeKind::Ntp);
        let target = parse_udp_target("ntp:pool.ntp.org").unwrap();
        let ms = socks5_udp_probe(&proxy_addr.to_string(), &target, Duration::from_secs(1))
            .unwrap();
        assert!(ms >= 1);
        stop.store(true, Ordering::SeqCst);

        // Unreachable proxy port fails quickly.
        let dead = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let dead_addr = dead.local_addr().unwrap();
        drop(dead);
        let err = socks5_udp_probe(&dead_addr.to_string(), &target, Duration::from_millis(300))
            .unwrap_err();
        assert!(err == "refused" || err == "failed", "unexpected {err}");
    }

    /// Local HTTP server that serves `body` or stalls.
    fn mock_http(body: Vec<u8>, status: u16, stall: bool) -> (SocketAddr, Arc<AtomicBool>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        thread::spawn(move || {
            while !stop2.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                        let mut buf = [0u8; 1024];
                        let _ = stream.read(&mut buf);
                        if stall {
                            // Hold the connection open without replying.
                            thread::sleep(Duration::from_millis(500));
                            continue;
                        }
                        let reason = if status == 200 { "OK" } else { "Error" };
                        let head = format!(
                            "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(&body);
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        (addr, stop)
    }

    #[test]
    fn download_speed_measures_capped_body_and_reports_main_errors() {
        let body = vec![b'x'; 64 * 1024];
        // Start server returning 64 KiB.
        let (addr, stop) = mock_http(body.clone(), 200, false);
        let url = format!("http://{addr}/file");
        let sample =
            measure_download_speed(None, &url, Duration::from_secs(2), 16 * 1024).unwrap();
        assert_eq!(sample.bytes, 16 * 1024);
        assert!(sample.bytes_per_sec > 0);
        assert!(sample.elapsed_ms >= 1);

        // Full body when page size exceeds body.
        let sample = measure_download_speed(None, &url, Duration::from_secs(2), 0).unwrap();
        assert_eq!(sample.bytes, body.len() as u64);
        stop.store(true, Ordering::SeqCst);

        // Non-success HTTP status.
        let (addr, stop) = mock_http(vec![b'n'; 10], 500, false);
        let url = format!("http://{addr}/err");
        let err = measure_download_speed(None, &url, Duration::from_secs(1), 1024).unwrap_err();
        assert_eq!(err, "HTTP 500");
        stop.store(true, Ordering::SeqCst);

        // Stalled server times out.
        let (addr, stop) = mock_http(Vec::new(), 200, true);
        let url = format!("http://{addr}/slow");
        let err = measure_download_speed(None, &url, Duration::from_millis(150), 1024).unwrap_err();
        assert_eq!(err, "timeout");
        stop.store(true, Ordering::SeqCst);

        // Page-size conversion clamps.
        assert_eq!(page_size_bytes_from_kb(0), 1024 * 1024);
        assert_eq!(page_size_bytes_from_kb(128), 128 * 1024);
        assert_eq!(page_size_bytes_from_kb(1_000_000), 65_536 * 1024);
    }
}
