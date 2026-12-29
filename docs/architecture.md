# Bifrost — architecture & build contract

Bifrost is a native desktop **v2ray/Xray client** built with [Rune](https://github.com/anomalyco/rune)
(Rust UI) in the spirit of v2rayN / v2box: add subscription URLs, load every connection from them,
inspect / latency-test / switch servers, and connect through a local proxy core.

```
crates/
  bifrost-core/   pure Rust, no Rune: model, share-link parser, subscription fetch/decode,
                  v2rayN import, sing-box + xray config generation, persistence, engine, backend
  bifrost/        Rune app (rune + rune-kit): thin UI over bifrost-core::Backend
```

Rune is pinned to `146052408d01d631e93a67dfcd00de40037fb40b` (cached source at
`~/.cargo/git/checkouts/rune-c9b805e9ed8a3730/1460524`). `rune-kit` is pinned identically.
`rust-toolchain.toml` pins Rust 1.99.1.

## Verified environment facts (lead recon)

- Rune headless works here with GPU (`--snap out.png --size 1200x780 [--theme dark|light] [--scale 2]`,
  `--tree out.json`, `--script steps.json`). Build+snap of a hello app took ~1 min.
  Check/build is much faster when reusing ezdlr's compiled Rune artifacts:
  `CARGO_TARGET_DIR=/home/ronin/Projects/ezdlr-rune/target cargo build -p bifrost`.
- Proxy cores on this machine (v2rayN's copies, **do not modify or kill v2rayN pid 1960 on :10808**):
  - `~/.local/share/v2rayN/bin/sing_box/sing-box` — sing-box **1.13.19** (tags include
    `with_clash_api`, `with_quic`, `with_wireguard`, `with_utls`, `with_naive_outbound`).
  - `~/.local/share/v2rayN/bin/xray/xray` — Xray **26.7.28**.
- The user's v2rayN data: `~/.local/share/v2rayN/guiConfigs/guiNDB.db` (SQLite, read-only for us):
  tables `SubItem` (9 subscriptions, 7 remote with URLs, 2 local groups) and `ProfileItem`
  (329 profiles: VLESS 202, Shadowsocks 43, WireGuard 41, VMess 30, Hysteria2 8, Trojan 4, SOCKS 1).
  Networks seen: raw, xhttp (53 VLESS), ws, httpupgrade, grpc; security: tls, reality.
- The shell has `HTTP_PROXY=http://127.0.0.1:10808` (v2rayN's running xray). Do not rely on that
  in app code; it is fine for live network tests. Never print or commit subscription URLs,
  credentials or real server addresses from the DB; only masked/aggregate info.
- Live tests confirmed with real v2rayN nodes (in `/tmp/opencode/sb`): a single sing-box 1.13.19
  process running **all** sing-box-compatible profiles as outbounds behind a `selector` outbound
  tagged `proxy`, a `mixed` inbound on 127.0.0.1:20808 and `experimental.clash_api` on
  127.0.0.1:20809 works:
  - `GET /proxies` lists selector + every outbound; `PUT /proxies/proxy {"name":"<tag>"}` switches
    (HTTP 204); `GET /proxies/<tag>/delay?timeout=4000&url=<urlencoded>` returns `{"delay": ms}`
    or HTTP 504/503 (works for real nodes, ~220–670 ms).
  - `GET /connections` returns cumulative `uploadTotal`/`downloadTotal`; delta/second = speed.
  - Real traffic through the mixed inbound worked (HTTP 204 via a selected node).
- **sing-box 1.13 does NOT support the `xhttp` transport** (`unknown transport type: xhttp`).
  XHTTP profiles (and VLESS `mlkem768x25519plus…` encryption, Hysteria v1, SSR) need **Xray**
  (or are unsupported). `xray run -test -c cfg.json` validates config ("Configuration OK").
- sing-box WireGuard in 1.13 is an **endpoint**, not an outbound:
  `{"type":"wireguard","tag":"<tag>","address":["172.16.0.2/32",...],"private_key":"<std base64>",
    "peers":[{"address":"host","port":51820,"public_key":"<std base64>","allowed_ips":["0.0.0.0/0","::/0"],
    "pre_shared_key":"..."?}]}`
  and its tag can be listed in the selector's `outbounds`.
- sing-box 1.13 outbound field names verified with `sing-box check`:
  vless `{uuid, flow?, tls?, transport?}`; vmess `{uuid, alter_id, security, tls?, transport?}`;
  trojan `{password, tls, transport?}`; shadowsocks `{method, password, plugin?, plugin_opts?}`;
  hysteria2 `{password, obfs?:{type:"salamander",password}, tls:{enabled:true, server_name, alpn:["h3"]?}}`;
  anytls `{password, tls}`; tuic `{uuid, password, congestion_control?, udp_relay_mode?, tls:{alpn:["h3"]}}`;
  socks `{version:"5", username?, password?}`; http `{username?, password?, tls?}`.
  TLS object: `{enabled:true, server_name, insecure, alpn?, utls?:{enabled:true, fingerprint},
  reality?:{enabled:true, public_key, short_id}}` (reality public key is *unpadded URL-safe* base64).
  Transports: `ws {path, headers:{Host}}`, `grpc {service_name}`, `httpupgrade {host, path}`,
  `http {host?, path}`. No `xhttp` in sing-box.
- Xray outbound JSON: `protocol` + `settings` (`vnext`/`servers`) + `streamSettings`
  (`network`, `security` none|tls|reality, `tlsSettings`, `realitySettings`, and
  `wsSettings`/`grpcSettings`/`xhttpSettings`/`httpupgradeSettings`/`tcpSettings`).

## Data model (`bifrost-core::model`)

All structs `Serialize + Deserialize + Clone + Debug`, with `Default` where sensible.

```rust
enum Protocol { Vmess, Vless, Trojan, Shadowsocks, ShadowsocksR, Hysteria, Hysteria2, Tuic,
                WireGuard, AnyTls, Socks, Http, Naive, Custom }
enum TlsMode { None, Tls, Reality }            // default None
enum SubKind { Remote, Local }                 // Local = group without URL (manual / v2rayN local groups)
enum ThemePref { System, Light, Dark }

struct Subscription { id: String, name: String, url: String, kind: SubKind, enabled: bool,
                      updated_at: Option<i64>, update_interval_hours: Option<u32>,
                      usage: Option<SubUsage>, last_error: Option<String>, sort: u32,
                      extra_urls: Vec<String>, user_agent: String, filter: String,
                      convert_target: String, memo: String, headers_json: String,
                      pre_resolve_domains: Option<bool>, collapsed: bool }
struct SubscriptionEdit { name, urls /*newline/comma*/, enabled, sort: Option<u32>,
                          user_agent, filter, convert_target, memo, headers_json,
                          pre_resolve_domains: Option<bool> }

struct SubUsage { upload: u64, download: u64, total: u64, expire: Option<i64> }  // expire unix secs

struct Profile {
  id: String, sub_id: Option<String>, remarks: String, protocol: Protocol,
  address: String, port: u16,
  uuid: Option<String>, password: Option<String>, username: Option<String>,
  method: Option<String>, alter_id: u16, flow: Option<String>, encryption: Option<String>,
  network: String,              // "tcp" (normalize raw->tcp), "ws","grpc","http","httpupgrade","xhttp","kcp","quic"
  header_type: Option<String>, host: Option<String>, path: Option<String>,
  service_name: Option<String>, mode: Option<String>,
  tls: TlsMode, sni: Option<String>, alpn: Vec<String>, fingerprint: Option<String>,
  allow_insecure: bool, public_key: Option<String>, short_id: Option<String>,
  spider_x: Option<String>, mldsa65_verify: Option<String>, ech_config_list: Option<String>,
  plugin: Option<String>, plugin_opts: Option<String>,
  ssr_protocol: Option<String>, ssr_protocol_param: Option<String>,
  ssr_obfs: Option<String>, ssr_obfs_param: Option<String>,
  obfs: Option<String>, obfs_password: Option<String>, ports: Option<String>,
  up_mbps: Option<u32>, down_mbps: Option<u32>, congestion_control: Option<String>,
  udp_relay_mode: Option<String>,
  private_key: Option<String>, peer_public_key: Option<String>, preshared_key: Option<String>,
  local_address: Vec<String>, reserved: Vec<u8>, mtu: Option<u32>,
  raw_link: Option<String>, added_at: i64,
}
```

- `Profile` also exposes stable `id` (e.g. `p` + 16 hex of FNV-1a over normalized link / canonical
  fields), `dedupe_key()` (same without remarks/sub/added_at), `endpoint()`, `transport_label()`
  ("TCP", "WS · TLS", "XHTTP · Reality", …), `protocol_label()`.
- `Settings { mixed_port: u16 (20808), api_port: u16 (20809), sing_box_path: String,
  xray_path: String, test_url: String ("https://www.gstatic.com/generate_204"), test_timeout_ms: u32 (5000),
  speed_test_url: String ("https://speed.cloudflare.com/__down?bytes=10485760"),
  speed_test_timeout_ms: u32 (10000), speed_test_page_size_kb: u32 (1024),
  speed_ping_test_url: String ("" = use test_url), udp_test_target: String ("ntp:pool.ntp.org"),
  mixed_concurrency_count: u32 (10), real_test_concurrency: u32 (10),
  tcp_test_concurrency: u32 (32), test_preset: String ("balanced"|"fast"|"thorough"|"custom"),
  auto_test_after_update: bool (false), auto_remove_invalid: bool (false),
  auto_sort_after_test: bool (false), remove_invalid_from_results: bool (false),
  sub_user_agent: String ("v2rayN/7.25.6" or "Bifrost/0.1"),
  sub_convert_url: String (empty=off; `{0}` URL template), sub_update_use_proxy: bool (false),
  sub_update_selected_groups: Vec<String> (empty=all enabled), auto_update_hours: u32 (0=off),
  theme: ThemePref, system_proxy: bool, bypass_lan: bool, ..., routing: RoutingSettings,
  dns: DnsSettings, tun: TunSettings, system_proxy_settings: SystemProxySettings,
  tray: TraySettings, start_on_boot: bool, view: ViewSettings,
  keep_older_on_dedupe: bool (true), stats_enabled: bool (false),
  ip_api_url: String ("https://ipinfo.io/json"),
  webdav: WebDavSettings { url, username, password, directory ("bifrost_backup") },
  log: LogSettings { level ("warn"), to_file (true) }, ui: UiSettings { accent ("default" |
  "ember" | "teal" | "violet" | "green" | "amber" | "rose"), font_family ("Inter" |
  "IBM Plex Mono" | "System"), font_scale_percent (100, clamp 85–140), language ("en" |
  "zh-CN") }, hotkeys: HotkeySettings { in_app_enabled (true), global_enabled (false),
  bindings: BTreeMap<action id, accelerator> }, updates: UpdateSettings { app_update_url,
  sing_box_update_url, xray_update_url (GitHub release API defaults, empty disables),
  include_prerelease, use_proxy, auto_check }, clash: ClashSettings {
  connections_interval_ms (1000, clamp 250–10000), proxies_interval_ms (3000, clamp
  500–30000), sort ("host" | "rule" | "traffic" | "chains" | "age"), mixin_json: Option<String> } }`.
  All new objects/fields have `#[serde(default)]` with defaults off / historic behaviour so old
  `state.json` files load unchanged; `Backend::load` sanitizes settings (clamps frozen columns
  0–4, drops out-of-range window sizes, resets an invalid IP API URL, validates speed URL/
  timeout/page size, `speed_ping_test_url`, UDP target syntax, worker counts 1–128 and test
  preset; canonicalizes log level, whitelists accent/font/language, sanitizes hotkey overrides,
  validates update feed URLs (empty allowed), clamps Clash intervals/sort and drops a mixin that
  is not a JSON object).
- `ViewSettings { show_protocol, show_remarks, show_address, show_port, show_network,
  show_security, show_subscription, show_delay, show_speed, show_ip, show_today, show_total,
  hide_ip_column, frozen_columns: u8, auto_fit_columns, orientation: vertical|horizontal,
  row_height: compact|standard|comfortable, drag_sort, double_click_activate (true),
  window_width/window_height: Option<u32> }`.
- `ProfileStats { up, down, today_up, today_down, day }` (day = `unix_secs / 86400`; rollover
  zeroes daily counters), `IpInfo { ip, country, asn }`. `PersistedState` also carries
  `stats: BTreeMap<String, ProfileStats>` (`#[serde(default)]`).
- `TunSettings { enabled: false, integration: "singbox" | "xray_route_only",
  stack: "gvisor" | "system" | "mixed" (mixed), mtu: 9000, interface_name: "bifrost0",
  auto_route, strict_route, auto_redirect, ipv4_address: "172.19.0.1/30",
  ipv6_address: "fdfe:dcba:9876::1/126", icmp_policy: "auto" | "direct" | "proxy" | "block",
  auto_system_dns, dns_mode: "hijack" | "gateway" | "off", route_addresses,
  route_exclude_addresses, platform_http_proxy }`. `tun.rs` validates/sanitizes and builds
  the sing-box 1.13 `tun` inbound (`address` list — legacy `inet4_address`/`inet6_address`
  were removed in sing-box 1.12).
- `SystemProxySettings { mode: set | clear | leave, proxy_type: manual | pac, pac_url,
  custom_script_path, exceptions, not_proxy_local, protocol: auto | http | socks,
  backend: auto | gnome | kde | macos | windows | none }`.
- `TraySettings { enabled: false, hide_on_close: false, auto_hide_on_startup: false,
  show_in_dock: true, single_instance: true }`.
- `DnsSettings { enabled: false, use_system_hosts, add_common_hosts, hosts, direct_dns
  ("223.5.5.5"), remote_dns ("1.1.1.1"), bootstrap_dns ("8.8.8.8"), direct_expected_ips,
  fakeip_enabled, fakeip_global (true), fakeip_ipv4_range ("198.18.0.0/15"),
  fakeip_ipv6_enabled, fakeip_ipv6_range ("fc00::/18"), fakeip_filter, block_aaaa,
  block_binding_query, block_svcb_https, serve_stale, parallel_query, strategy_freedom
  ("AsIs"), strategy_proxy ("AsIs"), strategy_proxy_dial ("AsIs"), xray_dns_json,
  singbox_dns_json }` — all fields `#[serde(default)]`. Happy Eyeballs is shared with
  `Settings.happy_eyeballs`, not duplicated. `dns.rs` holds sanitize/validation, hosts-table
  and expected-IP parsing, common/system hosts and FakeIP pool-size helpers.
- `RoutingSettings { rules: Vec<RoutingRule>, default_outbound: String ("proxy"),
  routing_domain_strategy_xray/singbox, freedom_domain_strategy_xray/singbox,
  geo_source_url, srs_source_url, route_rules_template_source_url, geo_update_interval_hours,
  last_geo_update, preset, custom_ruleset_path_singbox, custom_ruleset_path_xray,
  second_port, lan_port }`; `RoutingRule` holds rule type (`routing`/`dns`/`all`), AND
  conditions (domain full/suffix/keyword/regex/geosite, ip CIDR/geoip/ext, ports,
  source ports, network, protocol, inbound tags, process name, source IP) and outbound
  target. `model.rs` defines the persisted types, `routing.rs` sanitization, presets and
  text/JSON import/export.
- `PersistedState { version: 1, subscriptions, profiles, settings, active_id: Option<String>,
  selected_id: Option<String>, policy_groups, stats }` saved as pretty JSON at
  `$BIFROST_CONFIG_DIR/state.json` (default `~/.config/bifrost`), dir 0700 / file 0600, atomic
  tmp+rename.

## Profile management (`bifrost-core::profiles`, `ipinfo`)

- `prepare_manual_profile(profile, existing_id)` trims fields, canonicalizes network, clears
  empty options/`raw_link`, forces TLS/QUIC/UDP where the protocol requires it, validates
  `xhttp_extra` JSON and credentials via `config::validate_profile_basic`, validates Custom
  raw config via `profile_from_custom_config`, keeps an edited profile's id stable, or assigns
  `compute_id()` for new profiles.
- `dedupe_profiles(profiles, stats, keep_older, protected_id)` groups by `dedupe_key()`, keeps
  the oldest (or newest) entry, always protects the active id, merges stats into the kept
  entry and returns removed ids + remap for selected ids.
- `reorder_profiles(profiles, ids, Up|Down|Top|Bottom)` reorders selected ids within their own
  `sub_id` group; `move_profile_before` backs drag-and-drop; `sort_profiles_by_delay` sorts a
  group by test result (reachable fastest/slowest, then failed, then untested).
- `profile_is_insecure` flags `allow_insecure` or missing TLS on TLS protocols.
- `compile_remarks_filter` (case-insensitive regex) and `compile_literal_filter` (invalid-regex
  fallback) back the UI filter bar.
- `ipinfo::parse_ip_info_response` accepts ipinfo/ip-api/ip.sb JSON shapes; `fetch_ip_info(url,
  proxy_url)` is a blocking client that ignores env proxies, optionally uses the local mixed
  proxy, and is only invoked by an explicit UI/backend lookup (tested against a local mock).

## Measurement helpers (`bifrost-core::measure`)

- `parse_udp_target(&str) -> Result<UdpTarget, String>` accepts `ntp:host[:port]`,
  `host:port`, `udp:host:port` and bracketed IPv6 (`[::1]:port`), rejecting empty hosts,
  spaces, missing/zero ports and bad brackets. `UdpProbeKind` is `Ntp` (48-byte NTP v4 client
  request validated against server mode reply) or `Echo` (any non-empty reply).
- `direct_udp_probe(target, timeout)` resolves/sends/recvs directly and returns round-trip ms
  or short error `dns`/`timeout`/`refused`/`failed`.
- `socks5_udp_probe(proxy_addr, target, timeout)` performs SOCKS5 no-auth handshake + UDP
  ASSOCIATE, resolves the relay endpoint (falling back to the proxy IP for unspecified bind
  addresses), sends the RFC1928 UDP datagram header + probe payload, strips the reply header,
  validates the payload and returns round-trip ms. Used by per-profile UDP tests through the
  transient mixed/SOCKS inbound.
- `measure_download_speed(Option<&str>, url, timeout, max_bytes) -> Result<SpeedSample, String>`
  uses `reqwest::blocking` (optional explicit proxy, no env proxy, no redirects), reads at
  most `max_bytes` (0 = EOF) in 16 KiB chunks, reports `HTTP <code>`, `failed` or `timeout`
  when the deadline passes before completion, and returns `SpeedSample { bytes_per_sec, bytes,
  elapsed_ms }`. `page_size_bytes_from_kb` clamps page size 1–65536 KiB.
- Default tests cover target parsing, direct NTP/echo probes, timeout/invalid replies, a mock
  local SOCKS5 UDP server round-trip, and a mock local HTTP server for capped downloads,
  HTTP errors and timeouts — no external network.

## Parsing (`bifrost-core::link`, `subscription`)

- `parse_link(&str) -> Result<Profile, LinkError>` supports:
  `vmess://` (base64 JSON and URI form), `vless://`, `trojan://`, `ss://` (SIP002 + legacy base64,
  plugins `obfs-local`/`simple-obfs`/`v2ray-plugin`), `ssr://`, `hysteria2://`/`hy2://`,
  `hysteria://` (v1), `tuic://`, `wireguard://`/`wg://`, `anytls://`, `socks://`/`socks5://`,
  `http://`/`https://` (only when an explicit port is present), `naive+https://`/`naive+quic://`.
  Fragment = remarks (percent-decoded). Unknown/broken lines are skipped with a recorded error.
- `parse_links(text) -> Vec<Result<Profile, LinkError>>` splits lines, ignores blanks/comments.
- Subscription body: raw link list, base64 (std/url-safe, whitespace tolerated, padding optional),
  or Clash YAML (`proxies:` list — best effort). Header helpers:
  `subscription-userinfo` (`upload=..; download=..; total=..; expire=..`),
  `profile-title` (plain or `base64:...`), `profile-update-interval` (hours),
  `content-disposition` filename fallback.
- `fetch_subscription(url, user_agent) -> Result<Fetched { body, suggested_name, usage,
  update_interval_hours }, SubError>` via `reqwest::blocking` (timeout ~20 s, redirects on);
  `fetch_subscription_with_options(url, &SubFetchOptions { user_agent, headers_json,
  proxy_url, convert_url, convert_target })` adds per-sub overrides. Extra headers JSON is
  validated as an object (string/number/bool values; names/values checked) and inserted over
  default `Accept: */*` and User-Agent; when a conversion target is set and the global
  conversion URL is configured, `build_convert_url` substitutes `{0}` (or appends `url=`) and
  appends `target=` unless present; an explicit `proxy_url` uses a no-system-proxy client with
  that HTTP proxy. With all new fields unset the original direct fetch/decode path is used.
  `parse_subscription_url_list` splits comma/newline URL lists (also stored as primary `url`
  plus `extra_urls`); backend fetches each URL, merges parsed profiles and metadata from the
  first response, applies the case-insensitive include-only remarks regex filter and
  per-sub/global pre-resolve.

## v2rayN import (`bifrost-core::v2rayn`)

Read-only SQLite via `rusqlite` (bundled) from a given path or default
`~/.local/share/v2rayN/guiConfigs/guiNDB.db` (also check `$HOME/.config/v2rayN` etc.).
- `SubItem`: `Id, Remarks, Url, Enabled, Sort, UpdateTime, SubItemType`. Empty `Url` => `SubKind::Local`.
- `ProfileItem` columns: `IndexId, ConfigType, Subid, Remarks, Address, Port, Password, Username,
  Network, StreamSecurity, Sni, Alpn, Fingerprint, PublicKey, ShortId, SpiderX, Mldsa65Verify,
  AllowInsecure, ProtoExtra, TransportExtra`.
  - v2rayN 7.25 puts the credential in `Password` (uuid / trojan password / ss password /
    hy2 password / wireguard private key); `Id` is usually empty.
  - `ProtoExtra` JSON: `Flow`, `VlessEncryption`, `SsMethod`, `AlterId`, `VmessSecurity`,
    `SalamanderPass`, `Ports` (hy2 hopping), `WgPublicKey`, `WgPresharedKey`,
    `WgInterfaceAddress` (comma list), `WgReserved`, `WgMtu`, `WgDns`.
  - `TransportExtra` JSON: `Host`, `Path` (percent-decode, e.g. `%2Fassignment` -> `/assignment`),
    `RawHeaderType`, `XhttpMode`, `XhttpExtra`, `GrpcAuthority`, `GrpcServiceName`, `GrpcMode`.
  - `ConfigType`: 1 VMess, 3 Shadowsocks, 4 SOCKS, 5 VLESS, 6 Trojan, 7 Hysteria2, 9 WireGuard
    (10 HTTP, 11 AnyTLS best effort). `StreamSecurity` "tls"/"reality"/"".
- Import merges subscriptions by URL (update name/usage) and profiles by `dedupe_key()`;
  profiles keep their v2rayN sub id mapping (re-key subscription ids deterministically, e.g.
  `s`+fnv1a(url) for remote, local groups `s`+fnv1a("local:"+name+":"+v2rayn_id)).
  Return a summary `{ subscriptions_added, profiles_added, profiles_skipped }`.

## Config generation (`bifrost-core::config`)

- `sing_box_supported(&Profile) -> Result<(), String>` — false for xhttp, SSR, Hysteria v1,
  Naive, protocol=Custom, VLESS encryption != "none". Also exclude broken profiles
  (empty address, port 0, missing uuid/password).
- `build_singbox_pool(profiles, &PoolOptions { mixed_port, api_port, active_tag: Option<&str>,
  bypass_lan }) -> Result<Value, ConfigError>`: log warn, clash_api on 127.0.0.1:api_port,
  mixed inbound 127.0.0.1:mixed_port (tag `socks`; `socks2`/`socks3` for optional second/LAN
  ports), outbounds `[selector "proxy" (all node tags, default active or first), ...nodes,
  direct "direct"]`, endpoints `[...wireguard endpoints]`, route rules
  sniff + private→direct (when bypass_lan) + `settings.routing.rules` (domains, geo rule sets,
  IP/CIDR, ports/ranges, network, protocol, inbound tags, process, source) + final outbound
  (default `proxy`). `route.default_domain_resolver` maps sing-box domain strategy and emits
  a local DNS server; optional `route.rule_set` entries come from geosite/geoip and custom
  rule-set paths. Node tag = profile id (must be a valid unique string). Profiles not
  sing-box-supported are skipped (caller filters).
- `build_singbox_single(profile, ...)` convenience (used only if pool start fails).
- `xray_required(&Profile) -> bool`, `build_xray_single(profile, &SingleOptions { mixed_port })
  -> Result<Value, ConfigError>`: mixed inbound + one outbound `proxy` with full streamSettings
  (ws/grpc/xhttp/httpupgrade/tcp, tls/reality, xhttp extra JSON passed through when present).
  With `Settings`: `routing.rules` translate to Xray `field` rules (domain prefixes, ip/geoip/
  ext, port/sourcePort, network, protocol, inboundTag, source; block uses blackhole, policy
  groups use balancers), final outbound emits a catch-all rule when not `proxy`, routing
  `domainStrategy` and freedom outbound `domainStrategy` apply, optional custom Xray rule file
  is appended, and inbounds carry `socks` / `socks2` / `socks3` tags. Validate generated JSON
  with `xray run -test -c` in tests when binaries exist.
- DNS (`Settings.dns.enabled`; off by default so existing configs are unchanged) is emitted
  in `build_singbox_pool_with_settings`, `build_singbox_single_with_settings`,
  `build_xray_config_with_settings`/`build_xray_single_with_settings` and therefore backend
  export and engine config paths including policy groups. Basic DNS builds hosts (system /
  common / `domain ip…` table), Direct/Remote/Bootstrap servers, FakeIP (`fakeip`/`fakedns`
  server plus ranges), query controls (AAAA/SVCB block rules, Xray stale/parallel fields,
  resolution strategies, shared Happy Eyeballs), and translates enabled RoutingRule entries
  with type `dns` or `all` into DNS rules (`all` also stays in route rules; `dns` is DNS-only).
  sing-box 1.13 uses `servers` + `rules` with `predefined`/logical fakeip-filter rules and
  response-IP expected validation; Xray uses the `dns` object with tagged name servers,
  `fakedns` pools, `expectedIPs`, and routes `direct-dns`/`dns-module` queries via routing
  rules. Non-empty `xray_dns_json` / `singbox_dns_json` overrides the basic DNS object for
  that core. Templates still deep-merge afterwards.

- TUN (`Settings.tun.enabled`; off by default) is emitted by `singbox_inbounds` as a `tun`
  inbound tagged `tun` for the native `singbox` integration (stack, MTU, auto_route,
  strict_route, address list, route_address, route_exclude_address, auto_redirect, optional
  platform.http_proxy), with tun route rules (hijack-dns when DNS mode is hijack/gateway and
  local DNS ensured; ICMP policy direct/proxy/block via protocol `icmp`). Xray has no native
  TUN inbound; the `xray_route_only` integration skips native tun in main configs and
  `build_singbox_tun_frontend_config` builds a companion sing-box config (`tun` inbound +
  SOCKS5 outbound to 127.0.0.1:mixed_port). Xray configs add the ICMP policy rule when TUN is
  enabled. `tun_platform.rs` implements auto system DNS to gateway (`resolvectl` Linux,
  `netsh` Windows).

## Engine (`bifrost-core::engine`)

- Core discovery: explicit settings path -> env (`BIFROST_SING_BOX`, `BIFROST_XRAY`) -> `PATH`
  (`sing-box`, `sing_box`, `xray`) -> v2rayN bin dirs
  (`~/.local/share/v2rayN/bin/sing_box/sing-box`, `.../xray/xray`) -> `/usr/bin`, `/usr/local/bin`.
- `Engine` owns child process(es), config files under `$CONFIG_DIR/run/`, log at `logs/core.log`.
- Pool engine (sing-box): start with all sing-box-supported profiles, wait until mixed port
  accepts TCP + Clash API answers (timeout ~4 s; capture stderr on failure), switch via
  `PUT /proxies/proxy`, delay via Clash API, traffic via `/connections` polling thread (1 s).
  `parse_connections_body` keeps per-connection `id/chains/upload/download` plus metadata
  (`host`, `destination_ip`, `destination_port`, `network`, `process`), `rule`, `rulePayload`
  and `start`; `parse_proxies_body`/`read_proxies` parse `/proxies` groups (Selector/URLTest/
  Fallback/others) with members, current selection and last delay; `switch_proxy` implements
  `PUT /proxies/:group`, `close_connection`/`close_all_connections` implement
  `DELETE /connections/:id` and `/connections`. The monitor diffs per-connection cumulative
  counters (`diff_chain_traffic`) and emits `EngineEvent::ProfileTraffic(Vec<(chain, up_delta,
  down_delta)>)` after each `Traffic` event (reserved `proxy`/`direct`/`reject`/`block` tags
  skipped) and `EngineEvent::Connections(Vec<ConnectionRecord>)` for live Clash views.
  `read_log_tail(path, max_lines, max_bytes)` safely reads a bounded `logs/core.log` tail and
  `clear_log_file` truncates it. `Engine::set_log_to_file` (also derived from
  `Settings.log.to_file` in start-with-settings paths) discards child stdout/stderr when off.
  Config log levels map through `canonical_log_level` (`debug/info/warn/error/none`),
  `singbox_log_level` (`debug/info/warn/error/panic`) and `xray_log_level`
  (`debug/info/warning/error/none`); sing-box configs also deep-merge `Settings.clash.mixin_json`
  after the configured template. `filter_log_lines` filters app/core log lines with a
  case-insensitive regex and literal fallback.
- Xray engine: single profile; start mixed inbound, wait for port, kill on stop/switch.
- `connect(profile_id)` picks pool vs xray automatically (xray for xray-required profiles).
- Real latency test (per profile): for sing-box-supported ids, run a transient test pool on
  free ports (pick unused ports, never clash with the live engine) and query Clash delay
  concurrently using `Settings.real_test_concurrency` workers (or `RealTestOptions.concurrency`
  when non-zero; no hard-coded worker limits). For xray-only ids: transient xray single + HTTP
  GET test URL (`Settings::effective_real_test_url()` = `speed_ping_test_url` when set, else
  `test_url`) through its local HTTP proxy, same configured concurrency. TCP latency: direct
  `TcpStream::connect_timeout` with configured `tcp_test_concurrency` workers. All tests never
  change `active_id` or the live engine.
- Speed test (`engine::speed_test`): concurrent worker pool bounded by
  `mixed_concurrency_count`; each profile gets an isolated transient sing-box single or Xray
  single process on a reserved free port, config/log files named `test-<pid>-<n>.json/.log`
  in `run/` and deleted by `ProcessGuard`, and downloads `speed_test_url` through its local
  mixed proxy via `measure_download_speed` (page size + timeout). UDP test (`engine::udp_test`):
  same isolated transient per-profile pattern, probes `udp_test_target` via
  `socks5_udp_probe`. Probe settings clone strips TUN, extra inbound ports, cache file,
  routing rules/custom rule files and forces final outbound `proxy` so a live engine and its
  TUN/extra ports are never disturbed. Unsupported profiles report `unsupported`; missing
  cores report `sing-box not found`/`xray not found`.
- TUN front-end companion: `start_tun_frontend` spawns sing-box with
  `run/tun-frontend.json`, tracks it in `extra_children` (killed by `stop()`), watches briefly
  for early exit, and applies/restores the optional system-DNS gateway hook.
- Stale children cleaned up on drop/`shutdown()` and before spawning new ones.

## Backend (`bifrost-core::backend`) — the UI's only handle

```rust
pub type Wake = Arc<dyn Fn() + Send + Sync>;
pub struct Backend { /* Arc<Inner> */ }
impl Backend {
  pub fn load(dir: PathBuf, wake: Wake) -> Backend;     // load state only, no network/process
  pub fn snapshot(&self) -> Snapshot;                    // cheap clone of current snapshot
  pub fn revision(&self) -> u64;
  // all commands are non-blocking; heavy work runs on std threads; each change bumps revision + wakes UI
  pub fn add_subscription(&self, url: String, name: Option<String>); // accepts URL list
  pub fn refresh_subscription(&self, id: &str);
  pub fn refresh_subscription_with_proxy(&self, id: &str, use_proxy: bool);
  pub fn refresh_all(&self);                             // honours selected groups + proxy setting
  pub fn refresh_all_with(&self, SubscriptionRefreshOptions);
  pub fn remove_subscription(&self, id: &str);           // removes its profiles too
  pub fn rename_subscription(&self, id: &str, name: &str);
  pub fn update_subscription_settings(&self, id: &str, SubscriptionEdit) -> Result<(), String>;
  pub fn reorder_subscriptions(&self, ids: &[String], ReorderAction) -> usize;
  pub fn set_subscription_collapsed(&self, id: &str, collapsed: bool);
  pub fn export_group_links(&self, sub_id: &str, base64: bool) -> String;
  pub fn import_links(&self, text: &str, group_name: Option<String>); // creates/reuses a Local group
  pub fn delete_profile(&self, id: &str);
  pub fn add_profile(&self, Profile) -> Result<String, String>;     // manual validate + add (Manual group default)
  pub fn update_profile(&self, Profile) -> Result<String, String>;  // stable id edit, restarts if active config changed
  pub fn save_profile(&self, Profile) -> Result<String, String>;    // add or update
  pub fn clone_profile(&self, id: &str) -> Option<String>;
  pub fn rename_profile(&self, id: &str, remarks: &str) -> bool;
  pub fn move_profiles_to_group(&self, ids: &[String], sub_id: Option<&str>) -> usize;
  pub fn reorder_profiles(&self, ids: &[String], ReorderAction) -> usize;
  pub fn move_profile_before(&self, drag_id: &str, target_id: &str) -> bool;
  pub fn delete_profiles(&self, ids: &[String]) -> usize;
  pub fn sort_profiles_by_delay(&self, sub_id: Option<&str>, ascending: bool) -> usize;
  pub fn remove_duplicate_profiles(&self) -> usize;                // honours settings.keep_older_on_dedupe
  pub fn remove_insecure_profiles(&self) -> usize;
  pub fn remove_failed_profiles(&self) -> usize;
  pub fn export_profiles_links(&self, ids: &[String]) -> String;
  pub fn export_profiles_links_with(&self, ids: &[String], base64: bool) -> String;
  pub fn export_profiles_v2rayn_uris(&self, ids: &[String]) -> String;
  pub fn clear_all_statistics(&self);
  // 3.9 sharing / backup / WebDAV / reset
  pub fn backup_json(&self) -> Result<String, String>;
  pub fn export_backup_to_file(&self, path: &Path) -> Result<BackupExportInfo, String>;
  pub fn validate_backup_file(&self, path: &Path) -> Result<BackupSummary, String>;
  pub fn validate_backup_text(&self, text: &str) -> Result<BackupSummary, String>;
  pub fn restore_backup_text(&self, text: &str, RestoreMode) -> Result<RestoreSummary, String>;
  pub fn restore_backup_file(&self, path: &Path, RestoreMode) -> Result<RestoreSummary, String>;
  pub fn reset_configuration(&self);
  pub fn webdav_check(&self, &WebDavSettings) -> Result<(), String>;
  pub fn webdav_backup(&self, &WebDavSettings) -> Result<(), String>;
  pub fn webdav_download(&self, &WebDavSettings) -> Result<String, String>;
  // 3.10 logs / Clash live views / updates
  pub fn refresh_core_log(&self);                                 // bounded logs/core.log tail -> snapshot.core_log
  pub fn clear_logs(&self);                                       // clears app logs + truncates core.log
  pub fn refresh_clash_connections(&self);                        // GET /connections -> snapshot.clash_connections
  pub fn refresh_clash_proxies(&self);                            // GET /proxies -> snapshot.clash_proxies
  pub fn close_clash_connection(&self, id: &str);                 // DELETE /connections/:id
  pub fn close_all_clash_connections(&self);                      // DELETE /connections
  pub fn switch_clash_proxy(&self, group: &str, member: &str);    // PUT /proxies/:group
  pub fn lookup_ip_info(&self, id: Option<&str>);                 // explicit, through local proxy while running
  pub fn copy_link(&self, id: &str) -> Option<String>;   // re-export link (raw_link or build from profile)
  pub fn select_profile(&self, id: Option<&str>);        // inspector selection
  pub fn connect(&self, id: &str);                       // activate + start/switch engine
  pub fn disconnect(&self);
  pub fn reconnect(&self);                               // restart active profile
  pub fn test_tcp(&self, ids: Vec<String>);
  pub fn test_real(&self, ids: Vec<String>);
  pub fn test_speed(&self, ids: Vec<String>);
  pub fn test_udp(&self, ids: Vec<String>);
  pub fn remove_invalid_results(&self) -> usize;          // clear failed delay/speed/UDP results
  pub fn test_all(&self, real: bool);
  pub fn update_settings(&self, settings: Settings);     // persists; restarts engine if running
  pub fn update_routing(&self, routing: RoutingSettings); // persists/restarts (3.3)
  pub fn update_dns(&self, dns: DnsSettings);             // persists/restarts (3.4)
  pub fn restart_elevated(&self) -> Result<(), String>;  // pkexec/UAC/osascript
  pub fn enable_uwp_loopback(&self) -> Result<(), String>; // Windows only
  pub fn import_v2rayn(&self, db_path: Option<PathBuf>);
  pub fn v2rayn_default_path() -> Option<PathBuf>;
  pub fn dismiss_notice(&self, id: u64);
  pub fn clear_delays(&self);
  pub fn set_proxy_env(&self, ...)? // not needed; UI copies the mixed address
  pub fn shutdown(&self);
}
// update_settings also: restart on TUN changes, sync autostart on
// start_on_boot changes, and apply/clear system proxy according to
// SystemProxySettings mode when running/disconnected.
// Engine TUN route-only companion is started for all connect paths when
// TunSettings::route_only_frontend(); Xray native TUN requests warn.
// system_proxy.rs plans GNOME/KDE/macOS/Windows commands purely (unit-tested),
// applies only on the matching target OS with BIFROST_NO_SYSTEM_PROXY guard.
// autostart.rs writes/removes Linux ~/.config/autostart/bifrost.desktop,
// macOS LaunchAgent or Windows HKCU Run (BIFROST_NO_AUTOSTART guard).
// elevation.rs builds elevated relaunch commands and UWP CheckNetIsolation.

pub struct Snapshot {
  pub subscriptions: Vec<Subscription>, pub profiles: Vec<Profile>,
  pub settings: Settings, pub active_id: Option<String>, pub selected_id: Option<String>,
  pub engine: EngineStatus, pub traffic: Traffic,
  pub delays: HashMap<String, Delay>, pub speeds: HashMap<String, SpeedState>,
  pub udp_delays: HashMap<String, UdpState>, pub busy: Busy, pub notices: Vec<Notice>,
  pub logs: Vec<String>, pub core_log: String, pub stats: BTreeMap<String, ProfileStats>,
  pub profile_speeds: HashMap<String, (u64, u64)>, pub ip_info: HashMap<String, IpInfo>,
  pub clash_connections: Vec<ConnectionRecord>, pub clash_proxies: Vec<ProxyGroup>,
  pub clash_error: Option<String>, pub revision: u64,
}
enum EngineStatus { Stopped, Starting { core: CoreKind, profile: Option<String> },
                    Running { core: CoreKind, since: i64 }, Failed { message: String } }
enum CoreKind { SingBox, Xray }
struct Traffic { up_bps: u64, down_bps: u64, total_up: u64, total_down: u64, connections: u32 }
enum Delay { Testing, Ok { ms: u32, real: bool }, Failed { message: String, real: bool } }
enum SpeedState { Testing, Ok { bytes_per_sec: u64, bytes: u64, elapsed_ms: u64 }, Failed { message: String } }
enum UdpState { Testing, Ok { ms: u32 }, Failed { message: String } }
struct Busy { refreshing_subs: HashSet<String>, real_testing: bool, tcp_testing: bool,
              speed_testing: bool, udp_testing: bool, importing: bool, ip_lookup: HashSet<String> }
struct Notice { id: u64, kind: NoticeKind /* Info, Success, Warning, Error */, text: String }
```
- `test_tcp`, `test_real`, `test_speed` and `test_udp` each guard against concurrent batches
  of the same kind, mark targets `Testing`, pass configured worker counts to the engine, and
  push a completion notice. When a batch finishes, `apply_post_test_workflow` honours
  `Settings.auto_remove_invalid` (delete profiles with failed delay/speed/UDP results),
  `auto_sort_after_test` (`sort_profiles_by_delay_in_groups`, stable per group) and
  `remove_invalid_from_results` (prune failed result entries). `fetch_sub_blocking` also prunes
  stale result maps for removed subscription profiles and, when `auto_test_after_update` is
  on, starts a TCP test for the newly fetched profile ids. All workflow toggles default off.
  Subscription fetches honour `enabled`, per-sub UA/headers/filter/pre-resolve/convert target,
  multi-URL merge, `sub_update_selected_groups` and `sub_update_use_proxy` (scheduler and
  `refresh_all`; clean error without network when the local proxy is requested while the
  engine is stopped); the scheduled path skips due subscriptions when proxy mode is on but
  disconnected. Subscription `sort` orders groups (reorder Up/Down/Top/Bottom reassigns it)
  and persists collapse state.
- `EngineEvent::ProfileTraffic` deltas are resolved against profile ids/remarks; when
  `settings.stats_enabled` the backend accumulates `ProfileStats` (today rolls by UTC day),
  updates live `profile_speeds`, persists throttled every 5 s / on dirty shutdown, and clears
  both on `clear_all_statistics`. Profile deletion/dedupe cleans/merges stats and IP info.
- Notices are also the UI toast source; backend keeps newest ~12, UI can dismiss.
- Local latency/discovery state must be serializable: conversion between `PersistedState` and
  `Snapshot` is internal.
- Persist on any mutation (state.json) off the UI thread.

## Sharing, export, backup (3.9)

- `qr.rs`: `encode_text` (qrcodegen, ECC Medium) → `QrMatrix` with RGBA/PNG/SVG renderers;
  `decode_image_bytes` / `decode_rgba` (rqrr + image, PNG/JPEG/GIF/WebP/BMP, 32 MiB/2048 px
  guards). Round-trip tests cover encode → PNG → decode.
- `v2rayn_uri.rs`: `inner_uri_for_profile` / `export_inner_uris` produce
  `v2rayn://<configtype>/<url-safe-base64-no-pad>` of a compact v2rayN `ProfileItem` JSON
  (`ConfigVersion` 4, `Password`/`Username`, `StreamSecurity`, `Sni`, `Alpn`, TLS/Reality
  fields, `ProtoExtra` and `TransportExtra` JSON strings); `parse_inner_uri` decodes for tests.
  Skipped: SSR, Hysteria v1, Custom.
- `backup.rs`: `BackupEnvelope { format: "bifrost-backup", version: 1, created_at, app_version,
  state }`; `parse_backup` accepts the envelope or a raw `PersistedState` object, enforces size,
  format/version, validates each profile via `validate_profile_basic` (and custom JSON via
  `validate_custom_config`), unique ids and subscription references. `apply_restore` with
  `RestoreMode::Merge` (default) adds missing subscriptions/profiles/groups, remaps profile
  `sub_id`s, skips duplicates by id/dedupe key, keeps current settings/active; `Replace`
  replaces state and clears invalid active/selected ids. Files are written atomically-ish with
  0600 on Unix; error text never includes backup contents/secrets.
- `webdav.rs`: URL/directory validation (`..` rejected, default `bifrost_backup`), Basic auth,
  20 s timeout / 8 s connect timeout, MKCOL (405/409 parent handling), PUT probe + DELETE
  connection check, PUT/GET `bifrost-backup.json` with size guard; errors use status codes and
  `without_url()` so passwords/URLs are never leaked. Tests run a local mock WebDAV HTTP server.
- `storage.rs`: `open_folder_plan(path, os)` + cfg-gated `open_folder` (xdg-open / open /
  explorer). UI uses Rune `Tx::open_path` (portal-backed, headless-safe).
- Backend methods above; Replace restore and reset stop a running core via the existing stop
  worker and clear runtime result maps; reset restores `Settings::default()`.
- UI: Dialog variants `Share`, `Export`, `Backup`, `ConfirmRestore`, `ConfirmReset`; Share
  renders `Pixels` QR; Export previews share links/Base64/v2rayN URIs/full config with clipboard
  + private file actions; Backup handles local files (native picker + path input), Merge/Replace
  selection, restore confirmation, and WebDAV save/check/upload/download via a background
  thread polled in `State::poll` (never blocks the UI); Add menu has one-click clipboard import
  and QR image/clipboard scanning; Settings → Data has Open folder / Reset / Export all /
  Backup & restore. Headless scenes `demo-share`, `demo-export`, `demo-backup`,
  `demo-confirm-reset`.

## 3.10 Logging, live views, customization, shortcuts & updates

- `hotkeys.rs`: `HOTKEY_ACTIONS` table (show_window, toggle_connection, cycle_server,
  multi_test, search, toggle_system_proxy, toggle_tun, open_routing/dns/logs/clash/shortcuts)
  with default accelerators; `parse_binding`/`normalize_binding` (Mod expands to Cmd on macOS
  else Ctrl, F1–F24/PrintScreen allowed alone), `HotkeyChord::matches`, `matches_binding`,
  `effective_binding`, `match_action`, `conflicting_actions`, `sanitize_hotkeys` (drops unknown/
  invalid, keeps explicit empty disables and drops values equal to defaults). Unit-tested.
- `updates.rs`: `parse_release_object`/`parse_release_feed` (single GitHub release object or
  `/releases` list, draft/prerelease filtering), `feed_url` (`releases/latest` → releases list
  for pre-release channel), `is_newer_version` (numeric semver-ish, pre-release ordering),
  `check_app_update`/`check_core_update` (configurable feed URLs, optional local HTTP proxy,
  no-proxy otherwise, 2 MiB body cap, sanitized errors without URLs), `release_asset_for_core`
  (platform/arch matching + archive preference), `download_core_asset` (stream to `.part`,
  256 MiB cap, pure-Rust SHA-256 digest verification when release `digest` present),
  `prepare_core_binary` (bare binary or system `tar`/`unzip` extraction), `install_core_binary`
  (explicit atomic replace, executable bit, `.bak` backup), `core_version`/
  `parse_core_version_output`, `updates_dir`. Mock local HTTP tests cover feed/list parsing,
  version ordering, asset selection, digest success/failure, download, install backup and
  offline URL errors; no real network in default tests.
- Engine/backend: see engine + backend additions above. Clash unavailable states are explicit
  (`clash_error` text) when disconnected or on Xray single; monitor `Connections` events update
  `clash_connections` while running. `sanitize_settings` validates all new fields; restart-
  sensitive changes include `log` and `clash.mixin_json`.
- UI: `i18n.rs` thread-local language with English + Simplified Chinese tables for key chrome
  strings; `theme::set_typography(scale, family)` + `theme::kit_for(dark, accent)` apply
  persisted font/scale/accent each frame (presets map to OpenCode colour scale steps);
  sidebar adds **Live connections** and **Logs** nav rows plus keyboard/updates footer icon
  buttons; new dialogs `Logs`, `Clash`, `Shortcuts`, `Updates` (plus Settings sections for
  appearance, logging/live views, updates & shortcuts). `State` holds log/Clash/shortcut/update
  drafts and one background update worker channel polled in `State::poll`; log/Clash dialogs
  auto-refresh on `tick_delay` timers. `main.rs` maps in-app key events through
  `State::handle_in_app_hotkey` (core matcher); `State::sync_hotkeys` registers/unregisters
  OS-global shortcuts via `AppHandle::register_shortcut_named` when `global_enabled` is on.
  View/Settings both toggle `ViewSettings.double_click_activate`; connection rows honour it.
  Headless demo scenes: `demo-logs`, `demo-core-log`, `demo-clash`, `demo-clash-proxies`,
  `demo-clash-mixin`, `demo-clash-unavailable`, `demo-shortcuts`, `demo-updates`,
  `demo-settings-zh` (all rendered; demo update/Clash/log actions are synthetic and never hit
  disk/network).

## UI (`crates/bifrost`) design spec

> **Shipped design:** the final UI follows the **OpenCode design language** through the
> `rune-theme-opencode` crate at the same pinned Rune rev (exact @opencode/ui palette, Inter +
> IBM Plex Mono, ember brand mark). It is deliberately calm and near-monochrome with hairline
> borders, small radii, monochrome protocol tags, semantic dots only for latency/status, and
> icon-only subscription row actions with hover tooltips. The bullet list below is the original
> layout brief; where it mentions gradients, colored tiles or pills, the shipped OpenCode theme
> takes precedence. See `README.md` for the final feature tour and screenshots.

- Window 1220x800, min 980x640, title "Bifrost", app id `dev.bifrost.app`.
- **Sidebar (~248 px)**: brand header (custom SVG bridge/arc logo + "Bifrost" + "Proxy client");
  nav rows `Connections` (with total count) and `Subscriptions` (with count); a "GROUPS" section
  with a row per subscription/local group (colored dot + name + count + error indicator), click
  filters the connection list, selected state highlighted; footer: compact connection status card
  (dot + Connected/Disconnected, active node name or hint, live ↓/↑ speed) and a `Settings` row.
- **Main header**: group title + subtitle (n connections · updated info), search field (filters
  remarks/address/protocol live), actions: `Test latency` button (TCP; secondary action "Real
  test" via small menu or split), `Add` (primary, opens Add Subscription dialog; secondary action
  "Import links…" and "Import from v2rayN"), and a prominent Connect / Disconnect button showing
  state (accent gradient when disconnected "Connect", outline/active when connected).
- **Status strip**: when connected/running: active profile name, protocol chip, local proxy
  `127.0.0.1:20808` with copy button, ⇣ up/down speeds + totals, optional traffic sparkline
  (last ~60 samples) and subscription usage context. When disconnected: understated hint
  ("Not connected — select a server and press Connect").
- **Connections list** (main, virtualized if practical for ~330 rows; otherwise efficient):
  grouped under the chosen filter; configurable persisted `ViewSettings` columns (Protocol,
  Remarks, Address, Port, Network, Security, Subscription, Delay, Speed, IP info, Today,
  Total) with hide-IP, auto-fit widths, compact/standard/comfortable row height, vertical list
  or horizontal card grid, and opt-in drag-to-sort payloads. Toolbar has remarks regex filter
  (Enter to apply; invalid warns + literal fallback), Select mode, and View dialog; batch bar
  has select all/clear, TCP/real test, move-to-group, up/down/top/bottom, export links and
  delete. Rows still single-click inspect / double-click connect. Add ▾ includes Add server…
  (manual Add/Edit dialog for all listed protocols via `server_form.rs`). Test menu includes
  real/TCP/speed/UDP tests, clear results, clear invalid results, sort by result, remove
  duplicates (keep-older setting), remove insecure, remove failed; batch bar includes Test
  speed / Test UDP. The optional Speed column shows `SpeedState` results and progress states
  (falling back to live speed for the active profile). Settings → Latency & speed testing
  exposes URLs, fast real ping URL, UDP target, timeouts, page size, worker concurrency, quick
  Fast/Balanced/Thorough presets, and Automatic test workflow toggles.
  Empty states for no profiles / no search results / failed subscription.
- **Inspector (~300 px, right)**: when a row is selected: remarks, protocol + transport/security
  chips, address:port, detail grid (network, TLS/SNI/Reality, flow, etc.), latency buttons (TCP /
  Real), MEASUREMENTS section with Speed/UDP results and buttons, optional TRAFFIC today/total
  section when statistics are enabled, CONNECTION INFO IP lookup section (explicit button,
  mockable URL), primary Connect/Active button, Edit / Clone / Rename, copy link/config,
  delete; otherwise friendly hint.
- **Subscriptions page** (when nav item selected): list/cards per subscription with name, URL
  host (+extra URL count), disabled OFF badge, memo, node count, usage progress bar
  (used/total, reset/expiry date), last update, error; header Update all; row actions
  collapse/expand, move up/down, open, Update, Update via proxy, Edit subscription, Copy group
  links, Delete; remote vs local badge; "Add subscription" CTA; v2rayN import hint if DB
  detected. Edit subscription dialog covers remarks, URL(s), enabled, sort, UA, filter regex,
  convert target, memo, headers JSON, pre-resolve override and group actions (copy links /
  Base64, Update now / via proxy). Settings adds conversion service URL, update-via-proxy,
  selected update groups, and shares the 3.7 auto workflow toggles. Connections All-view group
  headers toggle persisted collapse and a group-filtered view has an Update-this-group action.
- **Dialogs** (rune-kit Dialog): Add subscription (name, URL, hint), Import links (multiline +
  group name + paste-from-clipboard), Settings (ports, core paths + auto-detected status, test
  URL/timeout, subscription UA/auto-update, theme, system proxy toggle, rare data actions),
  Routing rules, DNS (basic / FakeIP / query controls / raw Xray+sing-box JSON / shared DNS
  rule list, opened from the sidebar or Settings → Network), TUN & system (TUN stack/MTU/
  routes/DNS/ICMP, system proxy modes/PAC/exceptions/script/protocol/backend, start on boot,
  tray/hide/auto-hide/dock/single-instance, elevated restart, Windows UWP loopback; sidebar
  or Settings → Network), confirm-delete (small). Close on success; toasts for results.
- **Theme**: polished custom Kit, dark default = deep slate/navy surfaces with cyan→teal accent
  (oklch ~0.75/0.14/195) and violet secondary accents; light theme = soft off-white/slate with
  deep teal accent. Support `--theme dark|light` (cx.system_dark()) and Settings theme override.
- **Desktop integration (main.rs/state.rs)**: `AppHandle` attached to state; `on_quit`
  shuts the backend down, `on_close_request` hides via `AppHandle::hide` when tray
  `hide_on_close` is on (otherwise closes), `on_reopen` shows the hidden window; single-
  instance honours `TraySettings.single_instance`; `poll` calls `State::sync_desktop` to
  create/update the Rune `Tray` (menu: show, connect, server switcher, system proxy, TUN,
  quit) and call `set_dock_icon`; `auto_hide_on_startup` hides at attach.
- **Headless scenes** (deterministic built-in demo data, never reading real config):
  `demo` (All connections, selected row, connected + speeds), `demo-subs`, `demo-empty`,
  `demo-dialog-sub`, `demo-edit-sub`, `demo-dialog-import`, `demo-server`, `demo-view`, `demo-batch`,
  `demo-settings`, `demo-logs`, `demo-core-log`, `demo-clash`, `demo-clash-proxies`,
  `demo-clash-mixin`, `demo-clash-unavailable`, `demo-shortcuts`, `demo-updates`,
  `demo-settings-zh`, `demo-connected` etc. Scenes must
  set state so `--scene demo --theme dark|light --snap out.png --size 1220x800 --scale 2`
  produces a full polished app frame. Demo data: 3 subscriptions + ~16 realistic sample nodes
  (VLESS/Reality, VMess WS, Trojan, Shadowsocks, Hysteria2, TUIC, WireGuard, SOCKS, HTTP) with
  synthetic names/addresses (`*.example.net`, `203.0.113.x`), latencies, usage numbers.
- Interactions must work headlessly via `--script` (click add-sub dialog, type, submit, select,
  search, filter group, switch page, toggle theme, etc.), and core-level flows are covered by
  `bifrost-core` tests. UI keeps `Backend` optional: `demo` scenes run without touching disk.

## Testing & hygiene

- `cargo test -p bifrost-core`: link parsing per protocol (tables of realistic synthetic links),
  subscription decode (base64/std/url-safe/plain/headers), config snapshots, DNS config
  translation for sing-box + Xray (unit tests validate generated JSON with local core binaries
  when present), TUN native/front-end config validation, system-proxy command plans, autostart
  file contents (temp dir), elevation/UWP command builders, settings persistence/sanitization,
  store round-trip,
  v2rayN import against a temp SQLite fixture (build one in the test; do not commit DB data),
  backend command flows with temp config dir, plus manual profile add/edit across every
  protocol, clone/move/reorder/dedupe options, view/settings persistence, stats clear,
  remarks regex fallback, IP API parsing/mock lookup, and 3.7 testing: speed/UDP parsing and
  measurement against local mock HTTP/UDP/SOCKS5 servers, probe temp-file cleanup and TUN/port
  isolation, sanitized testing settings persistence, unsupported-profile results, and
  auto-test + auto-sort / auto-remove / clear-invalid-results workflow against a mock
  subscription server; 3.8 adds mock-server tests for multi-URL merge, headers/UA override,
  regex filter, convert target URL construction through a mock conversion service, proxy
  request plumbing and clean disconnected failure, enabled/selected-group update workflow,
  edit validation, group reorder/collapse/export persistence, plus unit tests for URL lists,
  headers JSON, convert URL building and legacy Subscription JSON defaults. Headless scene
  `demo-edit-sub` renders the Edit subscription dialog.
- If `~/.local/share/v2rayN/guiConfigs/guiNDB.db` exists, run an *ignored-by-default* or
  env-gated live test (`BIFROST_LIVE=1`) that imports it read-only into a temp dir and asserts
  counts (>300 profiles, >=7 subs, xhttp/anytls/etc. map correctly, sing-box pool config passes
  `sing-box check`). Never write next to the real DB.
- Never hardcode or print real subscription URLs / UUIDs / passwords in source, tests, docs,
  screenshots or subagent reports. Use synthetic demo data for README screenshots.
- Do not touch `~/.local/share/v2rayN`, do not stop v2rayN's xray (pid 1960 / port 10808),
  do not change system proxy settings during development. Bifrost uses ports 20808/20809 by
  default; live tests use other/random ports and clean up child processes.
- Build fast: `CARGO_TARGET_DIR=/home/ronin/Projects/ezdlr-rune/target cargo build -p bifrost`
  (first build ~1 min, incremental much faster). Run headless from `/tmp/opencode` with explicit
  `BIFROST_CONFIG_DIR` for test data.
