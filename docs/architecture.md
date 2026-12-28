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
                      usage: Option<SubUsage>, last_error: Option<String>, sort: u32 }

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
  sub_user_agent: String ("v2rayN/7.25.6" or "Bifrost/0.1"), auto_update_hours: u32 (0=off),
  theme: ThemePref, system_proxy: bool, bypass_lan: bool }`.
- `PersistedState { version: 1, subscriptions, profiles, settings, active_id: Option<String>,
  selected_id: Option<String> }` saved as pretty JSON at `$BIFROST_CONFIG_DIR/state.json`
  (default `~/.config/bifrost`), dir 0700 / file 0600, atomic tmp+rename.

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
  update_interval_hours }, SubError>` via `reqwest::blocking` (timeout ~20 s, redirects on).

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
  mixed inbound 127.0.0.1:mixed_port, outbounds `[selector "proxy" (all node tags, default active
  or first), ...nodes, direct "direct"]`, endpoints `[...wireguard endpoints]`, route rules
  sniff + private→direct (when bypass_lan) + final `proxy`. Node tag = profile id (must be a
  valid unique string). Profiles not sing-box-supported are skipped (caller filters).
- `build_singbox_single(profile, ...)` convenience (used only if pool start fails).
- `xray_required(&Profile) -> bool`, `build_xray_single(profile, &SingleOptions { mixed_port })
  -> Result<Value, ConfigError>`: mixed inbound + one outbound `proxy` with full streamSettings
  (ws/grpc/xhttp/httpupgrade/tcp, tls/reality, xhttp extra JSON passed through when present).
  Validate generated JSON with `xray run -test -c` in tests when binaries exist.

## Engine (`bifrost-core::engine`)

- Core discovery: explicit settings path -> env (`BIFROST_SING_BOX`, `BIFROST_XRAY`) -> `PATH`
  (`sing-box`, `sing_box`, `xray`) -> v2rayN bin dirs
  (`~/.local/share/v2rayN/bin/sing_box/sing-box`, `.../xray/xray`) -> `/usr/bin`, `/usr/local/bin`.
- `Engine` owns child process(es), config files under `$CONFIG_DIR/run/`, log at `logs/core.log`.
- Pool engine (sing-box): start with all sing-box-supported profiles, wait until mixed port
  accepts TCP + Clash API answers (timeout ~4 s; capture stderr on failure), switch via
  `PUT /proxies/proxy`, delay via Clash API, traffic via `/connections` polling thread (1 s).
- Xray engine: single profile; start mixed inbound, wait for port, kill on stop/switch.
- `connect(profile_id)` picks pool vs xray automatically (xray for xray-required profiles).
- Real latency test (per profile): for sing-box-supported ids, run a transient test pool on
  free ports (pick unused ports, never clash with the live engine) and query Clash delay
  concurrently (8 workers). For xray-only ids: transient xray single + HTTP GET test URL through
  its local HTTP proxy (reqwest with a per-request proxy; 4 workers). TCP latency: direct
  `TcpStream::connect_timeout` (3 s) with resolve. All tests are cancellable/cheap and never
  change `active_id` or the live engine.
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
  pub fn add_subscription(&self, url: String, name: Option<String>);
  pub fn refresh_subscription(&self, id: &str);
  pub fn refresh_all(&self);
  pub fn remove_subscription(&self, id: &str);           // removes its profiles too
  pub fn rename_subscription(&self, id: &str, name: &str);
  pub fn import_links(&self, text: &str, group_name: Option<String>); // creates/reuses a Local group
  pub fn delete_profile(&self, id: &str);
  pub fn copy_link(&self, id: &str) -> Option<String>;   // re-export link (raw_link or build from profile)
  pub fn select_profile(&self, id: Option<&str>);        // inspector selection
  pub fn connect(&self, id: &str);                       // activate + start/switch engine
  pub fn disconnect(&self);
  pub fn reconnect(&self);                               // restart active profile
  pub fn test_tcp(&self, ids: Vec<String>);
  pub fn test_real(&self, ids: Vec<String>);
  pub fn test_all(&self, real: bool);
  pub fn update_settings(&self, settings: Settings);     // persists; restarts engine if running
  pub fn import_v2rayn(&self, db_path: Option<PathBuf>);
  pub fn v2rayn_default_path() -> Option<PathBuf>;
  pub fn dismiss_notice(&self, id: u64);
  pub fn clear_delays(&self);
  pub fn set_proxy_env(&self, ...)? // not needed; UI copies the mixed address
  pub fn shutdown(&self);
}

pub struct Snapshot {
  pub subscriptions: Vec<Subscription>, pub profiles: Vec<Profile>,
  pub settings: Settings, pub active_id: Option<String>, pub selected_id: Option<String>,
  pub engine: EngineStatus, pub traffic: Traffic,
  pub delays: HashMap<String, Delay>, pub busy: Busy, pub notices: Vec<Notice>,
  pub logs: Vec<String>, pub revision: u64,
}
enum EngineStatus { Stopped, Starting { core: CoreKind, profile: Option<String> },
                    Running { core: CoreKind, since: i64 }, Failed { message: String } }
enum CoreKind { SingBox, Xray }
struct Traffic { up_bps: u64, down_bps: u64, total_up: u64, total_down: u64, connections: u32 }
enum Delay { Testing, Ok { ms: u32, real: bool }, Failed { message: String, real: bool } }
struct Busy { refreshing_subs: HashSet<String>, real_testing: bool, tcp_testing: bool, importing: bool }
struct Notice { id: u64, kind: NoticeKind /* Info, Success, Warning, Error */, text: String }
```
- Notices are also the UI toast source; backend keeps newest ~12, UI can dismiss.
- Local latency/discovery state must be serializable: conversion between `PersistedState` and
  `Snapshot` is internal.
- Persist on any mutation (state.json) off the UI thread.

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
  grouped under the chosen filter; each row: protocol tile/badge (color-coded per protocol),
  remarks (truncated), secondary line `address:port · transport · security`, latency chip
  (colored by quality, spinner while testing), Active badge/dot for active node, hover state;
  click selects (inspector), double-click connects. Empty states for no profiles / no search
  results / failed subscription.
- **Inspector (~300 px, right)**: when a row is selected: remarks, protocol + transport/security
  chips, address:port, detail grid (network, TLS/SNI/Reality, flow, etc.), latency buttons (TCP /
  Real), primary Connect/Active button, copy link, delete; otherwise friendly hint.
- **Subscriptions page** (when nav item selected): list/cards per subscription with name, URL
  host, node count, usage progress bar (used/total, reset/expiry date), last update, error,
  actions Update / Rename / Delete; remote vs local badge; "Add subscription" CTA; v2rayN import
  hint if DB detected.
- **Dialogs** (rune-kit Dialog): Add subscription (name, URL, hint), Import links (multiline +
  group name + paste-from-clipboard), Settings (ports, core paths + auto-detected status, test
  URL/timeout, subscription UA/auto-update, theme, system proxy toggle, rare data actions),
  confirm-delete (small). Close on success; toasts for results.
- **Theme**: polished custom Kit, dark default = deep slate/navy surfaces with cyan→teal accent
  (oklch ~0.75/0.14/195) and violet secondary accents; light theme = soft off-white/slate with
  deep teal accent. Support `--theme dark|light` (cx.system_dark()) and Settings theme override.
- **Headless scenes** (deterministic built-in demo data, never reading real config):
  `demo` (All connections, selected row, connected + speeds), `demo-subs`, `demo-empty`,
  `demo-dialog-sub`, `demo-dialog-import`, `demo-settings`, `demo-connected` etc. Scenes must
  set state so `--scene demo --theme dark|light --snap out.png --size 1220x800 --scale 2`
  produces a full polished app frame. Demo data: 3 subscriptions + ~16 realistic sample nodes
  (VLESS/Reality, VMess WS, Trojan, Shadowsocks, Hysteria2, TUIC, WireGuard, SOCKS, HTTP) with
  synthetic names/addresses (`*.example.net`, `203.0.113.x`), latencies, usage numbers.
- Interactions must work headlessly via `--script` (click add-sub dialog, type, submit, select,
  search, filter group, switch page, toggle theme, etc.), and core-level flows are covered by
  `bifrost-core` tests. UI keeps `Backend` optional: `demo` scenes run without touching disk.

## Testing & hygiene

- `cargo test -p bifrost-core`: link parsing per protocol (tables of realistic synthetic links),
  subscription decode (base64/std/url-safe/plain/headers), config snapshots, store round-trip,
  v2rayN import against a temp SQLite fixture (build one in the test; do not commit DB data),
  backend command flows with temp config dir.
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
