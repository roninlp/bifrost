//! Draft state for the manual Add/Edit server dialog. Converts between the
//! structured [`Profile`] model and text/selection fields, then validates via
//! `bifrost_core::prepare_manual_profile` (same rules as the backend).

use bifrost_core::{
    CoreChoice, Profile, Protocol, TlsMode, prepare_manual_profile, now_unix,
};
use rune::TextEdit;

pub const PROTOCOLS: &[(Protocol, &str)] = &[
    (Protocol::Vless, "VLESS"),
    (Protocol::Vmess, "VMess"),
    (Protocol::Trojan, "Trojan"),
    (Protocol::Shadowsocks, "Shadowsocks"),
    (Protocol::Socks, "SOCKS"),
    (Protocol::Http, "HTTP"),
    (Protocol::Hysteria2, "Hysteria2"),
    (Protocol::Tuic, "TUIC"),
    (Protocol::WireGuard, "WireGuard"),
    (Protocol::AnyTls, "AnyTLS"),
    (Protocol::Naive, "Naive"),
    (Protocol::Masque, "MASQUE"),
    (Protocol::Custom, "Custom"),
];

pub const NETWORKS: &[(&str, &str)] = &[
    ("tcp", "TCP"),
    ("ws", "WS"),
    ("grpc", "gRPC"),
    ("http", "HTTP/2"),
    ("httpupgrade", "HTTPUpgrade"),
    ("xhttp", "XHTTP"),
    ("kcp", "mKCP"),
    ("quic", "QUIC"),
    ("udp", "UDP"),
];

pub const TLS_MODES: &[(TlsMode, &str)] = &[
    (TlsMode::None, "None"),
    (TlsMode::Tls, "TLS"),
    (TlsMode::Reality, "Reality"),
];

fn opt_text(v: &Option<String>) -> TextEdit {
    TextEdit::new(v.clone().unwrap_or_default())
}

fn u32_text(v: Option<u32>) -> TextEdit {
    TextEdit::new(v.map(|x| x.to_string()).unwrap_or_default())
}

fn parse_opt_u32(text: &str, label: &str) -> Result<Option<u32>, String> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(None);
    }
    t.parse::<u32>()
        .map(Some)
        .map_err(|_| format!("{label} must be a non-negative whole number"))
}

fn parse_opt_u16(text: &str, label: &str) -> Result<Option<u16>, String> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(None);
    }
    t.parse::<u16>()
        .map(Some)
        .map_err(|_| format!("{label} must be between 0 and 65535"))
}

fn split_list(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c == '\n' || c == '\r')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn parse_reserved(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for item in split_list(text) {
        let t = item.trim();
        let v = if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
            u8::from_str_radix(hex, 16)
        } else {
            t.parse::<u8>()
        };
        match v {
            Ok(b) => out.push(b),
            Err(_) => return Err("Reserved must be decimal bytes or 0x-hex, e.g. 1,2,3".into()),
        }
    }
    Ok(out)
}

#[derive(Clone)]
pub struct ServerDraft {
    pub editing_id: Option<String>,
    pub base: Profile,
    pub protocol_idx: usize,
    pub remarks: TextEdit,
    pub address: TextEdit,
    pub port: TextEdit,
    pub sub_id: Option<String>,
    pub uuid: TextEdit,
    pub password: TextEdit,
    pub username: TextEdit,
    pub method: TextEdit,
    pub alter_id: TextEdit,
    pub flow: TextEdit,
    pub encryption: TextEdit,
    pub network_idx: usize,
    pub header_type: TextEdit,
    pub host: TextEdit,
    pub path: TextEdit,
    pub service_name: TextEdit,
    pub mode: TextEdit,
    pub tls_idx: usize,
    pub sni: TextEdit,
    pub alpn: TextEdit,
    pub fingerprint: TextEdit,
    pub allow_insecure: bool,
    pub public_key: TextEdit,
    pub short_id: TextEdit,
    pub spider_x: TextEdit,
    pub mldsa65_verify: TextEdit,
    pub ech_config_list: TextEdit,
    pub xhttp_extra: TextEdit,
    pub plugin: TextEdit,
    pub plugin_opts: TextEdit,
    pub obfs: TextEdit,
    pub obfs_password: TextEdit,
    pub ports: TextEdit,
    pub up_mbps: TextEdit,
    pub down_mbps: TextEdit,
    pub congestion_control: TextEdit,
    pub udp_relay_mode: TextEdit,
    pub private_key: TextEdit,
    pub peer_public_key: TextEdit,
    pub preshared_key: TextEdit,
    pub local_address: TextEdit,
    pub reserved: TextEdit,
    pub mtu: TextEdit,
    pub dns: TextEdit,
    pub user_agent: TextEdit,
    pub region: TextEdit,
    pub raw_config: TextEdit,
    pub core_idx: usize,
    pub error: Option<String>,
}

impl Default for ServerDraft {
    fn default() -> Self {
        Self::new(&Profile::default(), None)
    }
}

impl ServerDraft {
    /// Fresh draft for a new server, defaulting to VLESS + TLS.
    pub fn new(base: &Profile, sub_id: Option<String>) -> Self {
        let mut draft = Self::from_parts(base, None, sub_id);
        draft.protocol_idx = PROTOCOLS
            .iter()
            .position(|(p, _)| *p == base.protocol)
            .unwrap_or(0);
        draft.tls_idx = 1; // TLS by default for new VLESS/Trojan etc.
        draft.core_idx = base
            .core_choice
            .map(|c| match c {
                CoreChoice::Auto => 0,
                CoreChoice::SingBox => 1,
                CoreChoice::Xray => 2,
            })
            .unwrap_or(0);
        draft
    }

    pub fn from_profile(p: &Profile) -> Self {
        Self::from_parts(p, Some(p.id.clone()), p.sub_id.clone())
    }

    fn from_parts(base: &Profile, editing_id: Option<String>, sub_id: Option<String>) -> Self {
        let protocol_idx = PROTOCOLS
            .iter()
            .position(|(p, _)| *p == base.protocol)
            .unwrap_or(0);
        let network_idx = NETWORKS
            .iter()
            .position(|(n, _)| *n == base.network.as_str())
            .unwrap_or(0);
        let tls_idx = TLS_MODES
            .iter()
            .position(|(t, _)| *t == base.tls)
            .unwrap_or(0);
        let core_idx = base
            .core_choice
            .map(|c| match c {
                CoreChoice::Auto => 0,
                CoreChoice::SingBox => 1,
                CoreChoice::Xray => 2,
            })
            .unwrap_or(0);
        Self {
            editing_id,
            base: base.clone(),
            protocol_idx,
            remarks: TextEdit::new(base.remarks.clone()),
            address: TextEdit::new(base.address.clone()),
            port: TextEdit::new(if base.port == 0 {
                String::new()
            } else {
                base.port.to_string()
            }),
            sub_id,
            uuid: opt_text(&base.uuid),
            password: opt_text(&base.password),
            username: opt_text(&base.username),
            method: opt_text(&base.method),
            alter_id: TextEdit::new(base.alter_id.to_string()),
            flow: opt_text(&base.flow),
            encryption: opt_text(&base.encryption),
            network_idx,
            header_type: opt_text(&base.header_type),
            host: opt_text(&base.host),
            path: opt_text(&base.path),
            service_name: opt_text(&base.service_name),
            mode: opt_text(&base.mode),
            tls_idx,
            sni: opt_text(&base.sni),
            alpn: TextEdit::new(base.alpn.join(", ")),
            fingerprint: opt_text(&base.fingerprint),
            allow_insecure: base.allow_insecure,
            public_key: opt_text(&base.public_key),
            short_id: opt_text(&base.short_id),
            spider_x: opt_text(&base.spider_x),
            mldsa65_verify: opt_text(&base.mldsa65_verify),
            ech_config_list: opt_text(&base.ech_config_list),
            xhttp_extra: opt_text(&base.xhttp_extra),
            plugin: opt_text(&base.plugin),
            plugin_opts: opt_text(&base.plugin_opts),
            obfs: opt_text(&base.obfs),
            obfs_password: opt_text(&base.obfs_password),
            ports: opt_text(&base.ports),
            up_mbps: u32_text(base.up_mbps),
            down_mbps: u32_text(base.down_mbps),
            congestion_control: opt_text(&base.congestion_control),
            udp_relay_mode: opt_text(&base.udp_relay_mode),
            private_key: opt_text(&base.private_key),
            peer_public_key: opt_text(&base.peer_public_key),
            preshared_key: opt_text(&base.preshared_key),
            local_address: TextEdit::new(base.local_address.join(", ")),
            reserved: TextEdit::new(
                base.reserved
                    .iter()
                    .map(|b| b.to_string())
                    .collect::<Vec<_>>()
                    .join(","),
            ),
            mtu: u32_text(base.mtu),
            dns: TextEdit::new(base.dns.join(", ")),
            user_agent: opt_text(&base.user_agent),
            region: opt_text(&base.region),
            raw_config: TextEdit::new(base.raw_config.clone().unwrap_or_default()),
            core_idx,
            error: None,
        }
    }

    pub fn protocol(&self) -> Protocol {
        PROTOCOLS
            .get(self.protocol_idx)
            .map(|(p, _)| *p)
            .unwrap_or(Protocol::Vless)
    }

    pub fn network(&self) -> &'static str {
        NETWORKS
            .get(self.network_idx)
            .map(|(n, _)| *n)
            .unwrap_or("tcp")
    }

    pub fn tls(&self) -> TlsMode {
        TLS_MODES
            .get(self.tls_idx)
            .map(|(t, _)| *t)
            .unwrap_or(TlsMode::None)
    }

    pub fn core_choice(&self) -> CoreChoice {
        match self.core_idx {
            1 => CoreChoice::SingBox,
            2 => CoreChoice::Xray,
            _ => CoreChoice::Auto,
        }
    }

    /// Zero out protocol-specific fields when the user switches protocol so
    /// hidden leftovers don't enter the dedupe key or exported link.
    pub fn select_protocol(&mut self, idx: usize) {
        if idx >= PROTOCOLS.len() || idx == self.protocol_idx {
            return;
        }
        self.protocol_idx = idx;
        let proto = self.protocol();
        // Sensible transport/TLS defaults per protocol.
        match proto {
            Protocol::Hysteria2 | Protocol::Tuic | Protocol::AnyTls | Protocol::Naive
            | Protocol::Masque => {
                self.tls_idx = 1;
            }
            Protocol::Vless | Protocol::Vmess | Protocol::Trojan => {}
            Protocol::Shadowsocks | Protocol::Socks | Protocol::Http | Protocol::WireGuard
            | Protocol::Custom => {
                self.tls_idx = 0;
            }
            _ => {}
        }
        match proto {
            Protocol::WireGuard => {
                self.network_idx = NETWORKS.iter().position(|(n, _)| *n == "udp").unwrap_or(0);
            }
            Protocol::Masque => {
                self.network_idx = NETWORKS.iter().position(|(n, _)| *n == "quic").unwrap_or(0);
            }
            Protocol::AnyTls | Protocol::Shadowsocks | Protocol::Socks | Protocol::Http
            | Protocol::Custom => {
                self.network_idx = 0;
            }
            Protocol::Naive => {}
            _ => {}
        }
    }

    fn text_opt(edit: &TextEdit) -> Option<String> {
        let t = edit.text.trim();
        if t.is_empty() {
            None
        } else {
            Some(t.to_string())
        }
    }

    /// Build & validate a [`Profile`] from the draft fields.
    pub fn build_profile(&self) -> Result<Profile, String> {
        let proto = self.protocol();
        let port: u16 = if proto == Protocol::Custom {
            1
        } else {
            self.port
                .text
                .trim()
                .parse()
                .ok()
                .filter(|p| *p >= 1)
                .ok_or_else(|| "Port must be a number between 1 and 65535.".to_string())?
        };
        let mut p = Profile {
            id: self
                .editing_id
                .clone()
                .unwrap_or_else(|| self.base.id.clone()),
            sub_id: self.sub_id.clone(),
            protocol: proto,
            remarks: self.remarks.text.trim().to_string(),
            address: self.address.text.trim().to_string(),
            port,
            added_at: if self.base.added_at > 0 {
                self.base.added_at
            } else {
                now_unix()
            },
            transport: self.base.transport.clone(),
            detour: self.base.detour.clone(),
            previous_proxy: self.base.previous_proxy.clone(),
            next_proxy: self.base.next_proxy.clone(),
            raw_link: None,
            ..Profile::default()
        };
        p.region = Self::text_opt(&self.region);
        p.user_agent = Self::text_opt(&self.user_agent);
        p.sni = Self::text_opt(&self.sni);
        p.alpn = split_list(&self.alpn.text);
        p.fingerprint = Self::text_opt(&self.fingerprint);
        p.allow_insecure = self.allow_insecure;
        p.ech_config_list = Self::text_opt(&self.ech_config_list);

        match proto {
            Protocol::Custom => {
                p.raw_config = Self::text_opt(&self.raw_config);
                p.core_choice = match self.core_choice() {
                    CoreChoice::Auto => None,
                    c => Some(c),
                };
                return prepare_manual_profile(p, self.editing_id.as_deref());
            }
            Protocol::Vless => {
                p.uuid = Self::text_opt(&self.uuid);
                p.flow = Self::text_opt(&self.flow);
                p.encryption = Self::text_opt(&self.encryption);
                p.network = self.network().to_string();
                p.header_type = Self::text_opt(&self.header_type);
                p.host = Self::text_opt(&self.host);
                p.path = Self::text_opt(&self.path);
                p.service_name = Self::text_opt(&self.service_name);
                p.mode = Self::text_opt(&self.mode);
                p.tls = self.tls();
                p.public_key = Self::text_opt(&self.public_key);
                p.short_id = Self::text_opt(&self.short_id);
                p.spider_x = Self::text_opt(&self.spider_x);
                p.mldsa65_verify = Self::text_opt(&self.mldsa65_verify);
                p.xhttp_extra = Self::text_opt(&self.xhttp_extra);
            }
            Protocol::Vmess => {
                p.uuid = Self::text_opt(&self.uuid);
                p.alter_id = self
                    .alter_id
                    .text
                    .trim()
                    .parse::<u16>()
                    .map_err(|_| "Alter ID must be 0–65535.".to_string())?;
                p.encryption = Self::text_opt(&self.encryption);
                p.network = self.network().to_string();
                p.header_type = Self::text_opt(&self.header_type);
                p.host = Self::text_opt(&self.host);
                p.path = Self::text_opt(&self.path);
                p.service_name = Self::text_opt(&self.service_name);
                p.mode = Self::text_opt(&self.mode);
                p.tls = self.tls();
                p.public_key = Self::text_opt(&self.public_key);
                p.short_id = Self::text_opt(&self.short_id);
                p.spider_x = Self::text_opt(&self.spider_x);
                p.xhttp_extra = Self::text_opt(&self.xhttp_extra);
            }
            Protocol::Trojan => {
                p.password = Self::text_opt(&self.password);
                p.network = self.network().to_string();
                p.header_type = Self::text_opt(&self.header_type);
                p.host = Self::text_opt(&self.host);
                p.path = Self::text_opt(&self.path);
                p.service_name = Self::text_opt(&self.service_name);
                p.mode = Self::text_opt(&self.mode);
                p.tls = self.tls();
                p.public_key = Self::text_opt(&self.public_key);
                p.short_id = Self::text_opt(&self.short_id);
                p.spider_x = Self::text_opt(&self.spider_x);
                p.xhttp_extra = Self::text_opt(&self.xhttp_extra);
            }
            Protocol::Shadowsocks => {
                p.method = Self::text_opt(&self.method);
                p.password = Self::text_opt(&self.password);
                p.plugin = Self::text_opt(&self.plugin);
                p.plugin_opts = Self::text_opt(&self.plugin_opts);
                p.network = "tcp".to_string();
            }
            Protocol::Socks | Protocol::Http => {
                p.username = Self::text_opt(&self.username);
                p.password = Self::text_opt(&self.password);
                p.network = "tcp".to_string();
                p.tls = if proto == Protocol::Http {
                    self.tls()
                } else {
                    TlsMode::None
                };
            }
            Protocol::Hysteria2 => {
                p.password = Self::text_opt(&self.password);
                p.obfs = Self::text_opt(&self.obfs);
                p.obfs_password = Self::text_opt(&self.obfs_password);
                p.ports = Self::text_opt(&self.ports);
                p.up_mbps = parse_opt_u32(&self.up_mbps.text, "Up Mbps")?;
                p.down_mbps = parse_opt_u32(&self.down_mbps.text, "Down Mbps")?;
                p.network = "udp".to_string();
                p.tls = TlsMode::Tls;
            }
            Protocol::Tuic => {
                p.uuid = Self::text_opt(&self.uuid);
                p.password = Self::text_opt(&self.password);
                p.congestion_control = Self::text_opt(&self.congestion_control);
                p.udp_relay_mode = Self::text_opt(&self.udp_relay_mode);
                p.network = "udp".to_string();
                p.tls = TlsMode::Tls;
            }
            Protocol::WireGuard => {
                p.private_key = Self::text_opt(&self.private_key);
                p.peer_public_key = Self::text_opt(&self.peer_public_key);
                p.preshared_key = Self::text_opt(&self.preshared_key);
                p.local_address = split_list(&self.local_address.text);
                p.reserved = parse_reserved(&self.reserved.text)?;
                p.mtu = parse_opt_u32(&self.mtu.text, "MTU")?;
                p.dns = split_list(&self.dns.text);
                p.network = "udp".to_string();
                p.tls = TlsMode::None;
            }
            Protocol::AnyTls => {
                p.password = Self::text_opt(&self.password);
                p.network = "tcp".to_string();
                p.tls = TlsMode::Tls;
            }
            Protocol::Naive => {
                p.username = Self::text_opt(&self.username);
                p.password = Self::text_opt(&self.password);
                p.network = if self.network() == "quic" {
                    "quic".to_string()
                } else {
                    "tcp".to_string()
                };
                p.tls = TlsMode::Tls;
            }
            Protocol::Masque => {
                p.username = Self::text_opt(&self.username);
                p.password = Self::text_opt(&self.password);
                p.network = "quic".to_string();
                p.tls = TlsMode::Tls;
            }
            Protocol::ShadowsocksR | Protocol::Hysteria => {
                p.password = Self::text_opt(&self.password);
                p.method = Self::text_opt(&self.method);
                p.obfs = Self::text_opt(&self.obfs);
                p.obfs_password = Self::text_opt(&self.obfs_password);
                p.tls = TlsMode::None;
            }
        }
        let _ = parse_opt_u16(&self.alter_id.text, "Alter ID");
        prepare_manual_profile(p, self.editing_id.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_roundtrips_vless_and_validates() {
        let mut p = Profile {
            id: "p-edit".into(),
            protocol: Protocol::Vless,
            remarks: "Edge".into(),
            address: "203.0.113.10".into(),
            port: 443,
            uuid: Some("11111111-2222-3333-4444-555555555555".into()),
            network: "ws".into(),
            path: Some("/ws".into()),
            tls: TlsMode::Tls,
            sni: Some("edge.example.net".into()),
            alpn: vec!["http/1.1".into()],
            ..Profile::default()
        };
        p.assign_id();
        let mut draft = ServerDraft::from_profile(&p);
        draft.remarks = TextEdit::new("Edited");
        draft.alpn = TextEdit::new("h2, http/1.1");
        let built = draft.build_profile().unwrap();
        assert_eq!(built.id, p.id);
        assert_eq!(built.remarks, "Edited");
        assert_eq!(built.alpn, vec!["h2", "http/1.1"]);
        assert_eq!(built.tls, TlsMode::Tls);

        draft.port = TextEdit::new("99999");
        assert!(draft.build_profile().is_err());

        let mut add = ServerDraft::new(
            &Profile {
                protocol: Protocol::Vless,
                ..Profile::default()
            },
            None,
        );
        add.address = TextEdit::new("203.0.113.11");
        add.port = TextEdit::new("443");
        add.uuid = TextEdit::new("11111111-2222-3333-4444-555555555555");
        add.remarks = TextEdit::new("New VLESS");
        let built = add.build_profile().unwrap();
        assert_eq!(built.protocol, Protocol::Vless);
        assert_eq!(built.tls, TlsMode::Tls);
        assert!(built.id.starts_with('p'));
        assert_eq!(built.id, built.compute_id());
    }

    #[test]
    fn draft_builds_wireguard_custom_masque() {
        let mut wg = ServerDraft::from_profile(&Profile::default());
        wg.select_protocol(PROTOCOLS.iter().position(|(p, _)| *p == Protocol::WireGuard).unwrap());
        wg.address = TextEdit::new("wg.example.net");
        wg.port = TextEdit::new("51820");
        wg.private_key = TextEdit::new("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=");
        wg.peer_public_key = TextEdit::new("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=");
        wg.local_address = TextEdit::new("172.16.0.2/32, fd00::2/128");
        wg.reserved = TextEdit::new("1,2,3");
        wg.mtu = TextEdit::new("1420");
        let built = wg.build_profile().unwrap();
        assert_eq!(built.protocol, Protocol::WireGuard);
        assert_eq!(built.local_address.len(), 2);
        assert_eq!(built.reserved, vec![1, 2, 3]);
        assert_eq!(built.mtu, Some(1420));

        let mut custom = ServerDraft::from_profile(&Profile::default());
        custom.select_protocol(PROTOCOLS.iter().position(|(p, _)| *p == Protocol::Custom).unwrap());
        custom.remarks = TextEdit::new("My Custom");
        custom.raw_config = TextEdit::new(
            r#"{"outbounds":[{"type":"direct","tag":"direct"}],"inbounds":[{"type":"mixed","tag":"in","listen":"127.0.0.1","listen_port":20808}]}"#,
        );
        custom.core_idx = 1;
        let built = custom.build_profile().unwrap();
        assert_eq!(built.protocol, Protocol::Custom);
        assert_eq!(built.core_choice, Some(CoreChoice::SingBox));

        let mut masque = ServerDraft::from_profile(&Profile::default());
        masque.select_protocol(PROTOCOLS.iter().position(|(p, _)| *p == Protocol::Masque).unwrap());
        masque.address = TextEdit::new("203.0.113.20");
        masque.port = TextEdit::new("443");
        masque.password = TextEdit::new("token");
        let built = masque.build_profile().unwrap();
        assert_eq!(built.protocol, Protocol::Masque);
        assert_eq!(built.network, "quic");
        assert_eq!(built.tls, TlsMode::Tls);
    }
}
