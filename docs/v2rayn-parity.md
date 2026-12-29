# Bifrost ↔ v2rayN feature parity audit

Audited against Bifrost `crates/bifrost-core` + `crates/bifrost` (model, config
generators, engine, backend, UI) and v2rayN master (menus, Option Setting, Routing,
DNS, TUN, Subscription and backup views plus the local `guiNConfig.json` schema).

Legend: ✅ parity · 🟡 partial · ❌ missing and implementable.

## 1. Already at parity

| Area | Bifrost |
| --- | --- |
| Subscriptions | Add remote URL, rename, delete, refresh one/all, background auto-update (`auto_update_hours`), `subscription-userinfo`, `profile-title`, `profile-update-interval`; base64 / plain link list / Clash YAML; Local groups via pasted links |
| Import | Paste share links; read-only import from v2rayN `guiNDB.db` |
| Protocols (sing-box pool) | VLESS (Reality/TLS/WS/gRPC/HTTPUpgrade/HTTP), VMess, Trojan, Shadowsocks (+ obfs/v2ray-plugin), Hysteria2 (Salamander, port hopping), TUIC, WireGuard (endpoint), AnyTLS, SOCKS, HTTP |
| Protocols (Xray single) | VLESS Encryption, XHTTP, plain-TCP-header transports; auto-selected when needed |
| Connections UI | Group filter, live search, inspector, protocol/transport/security chips, copy link, delete, double-click connect, one-click connect/disconnect |
| Latency | TCP connect test and real delay test (transient core, Clash API delay / Xray probe), never disturbs the live connection |
| Dual core engine | sing-box pool selector with Clash API switching, live up/down speed + totals, per-node real delay; Xray single fallback; core auto-discovery |
| Local proxy | mixed SOCKS5/HTTP inbound on `127.0.0.1:20808`; optional GNOME system proxy; "Bypass LAN/loopback" route rule |
| Settings | Mixed port, Clash API port, sing-box/Xray paths, test URL, test timeout, subscription User-Agent, auto-update interval, theme System/Light/Dark, system proxy toggle, bypass LAN |
| App | State persistence (0600 JSON), notices/toasts, headless demo scenes |

## 2. Partial parity (extend what exists)

- **Sniffing** — implemented in 3.2 (enable/disable, destination override list, `route_only`
  on Xray; sing-box 1.13 only exposes the sniffer list and has no `fakedns`/`route_only`).
- **Routing** — rule model/persistence, sing-box + Xray rule translation, routing modal,
  final outbound, per-core routing/freedom domain strategies, geo sources/presets, inbound
  tags (`socks`/`socks2`/`socks3`) and custom rule-set paths implemented in 3.3. DNS-type
  rules are stored/edited and emitted into DNS sections once 3.4 custom DNS is enabled
  (`all` rules emit into both route and DNS tables); geo downloads run directly (no proxy
  toggle yet).
- **Auto-update** — global interval hours and `profile-update-interval` headers drive the
  scheduler; 3.8 adds the per-subscription `enabled` toggle (honoured by auto-update and
  Update all), selected update groups, update-via-proxy and the reworked workflow toggles
  (auto-test/auto-sort/auto-remove invalid/clear invalid results, shared with 3.7). A
  per-subscription interval override in the editor remains unimplemented.
- **Subscription metadata** — resolved in 3.8: the Edit subscription dialog/backend edits name,
  multiple comma/newline URLs, enabled, sort order, per-sub User-Agent, remarks regex filter,
  convert target, memo, extra HTTP headers JSON and pre-resolve override; conversion service
  URL, update-via-proxy and selected-group workflow settings live in Settings.
- **Core discovery** — explicit path / env / PATH / v2rayN folders; 3.10 adds core version
  display, configurable GitHub release update checks, download/verify and explicit install
  (plus per-protocol core mapping in 3.1). Third-party engine binaries are still not bundled.
- **Test concurrency** — resolved in 3.7: real/TCP/speed/UDP batches use configurable
  `real_test_concurrency`, `tcp_test_concurrency` and `mixed_concurrency_count` instead of
  hard-coded worker limits.
- **Traffic totals** — live global totals are still global; per-profile today/total counters and
  clear-all were added in 3.6 from the sing-box Clash `/connections` chains.
- **System proxy** — detailed modes/PAC/exceptions/backends added in 3.5; legacy GNOME
  `gsettings` toggle remains as the master switch.
- **WireGuard** — `WgDns` imported, stored on `Profile.dns`, parsed from `dns=` links and
  emitted in sing-box single configs via DNS servers detoured through the endpoint; the
  sing-box 1.13 endpoint itself has no `dns` field and the pool cannot apply per-profile DNS.
- **Themes** — System/Light/Dark plus safe accent presets, bundled/system font family, font size
  scale and English/Simplified-Chinese key-chrome i18n added in 3.10 (remaining strings fall
  back to English).
- **Logs** — resolved in 3.10: log viewer with regex filter/auto-refresh/pause, core log tail
  from `logs/core.log`, clear logs, core log level mapping for sing-box/Xray and file-log toggle.
- **Mux / fragment / KCP / gRPC tuning** — implemented in 3.2 globally in Settings and via
  `Profile.transport` overrides; the 3.6 manual server editor edits protocol/transport/security
  connection fields, while per-profile tuning overrides remain state-JSON/API only.
- **Dedupe** — "keep older entries" setting implemented in 3.6 (default on, matching historic
  behaviour); import and Remove duplicates both honour it.
- **Protocols parsed but unconnectable** — SSR, Hysteria v1, MASQUE (manual Add server and Custom
  full config exist; MASQUE still needs a third-party core or Custom config to connect).

## 3. Missing features & settings to implement

### 3.1 Protocols, cores, outbounds

- [x] NaiveProxy outbound (sing-box local core has `with_naive_outbound`) — config builder + routing.
- [x] Custom / full JSON configuration profile (Xray/sing-box config edited by user; can also
      cover MASQUE, SSR, Hysteria v1 via third-party cores) — model/parser/backend/engine/UI
      (`add_custom_profile`, `full_config`, `export_full_config_to_file`, Import custom config).
- [x] MASQUE server type (new v2rayN config type: parser, model, config, UI) — parsed/modeled
      from `masque://` / Clash YAML / v2rayN ConfigType 13 and listed; connect via a Custom
      full config (no native sing-box/Xray outbound).
- [ ] Pluggable core engines (mihomo/extXray/etc.) and per-config-type core mapping
      (`CoreTypeItem`): choose core for VMess, VLESS, Shadowsocks, SOCKS, Trojan, Hysteria2,
      WireGuard, HTTP, AnyTLS, TUIC, Naive, MASQUE, PolicyGroup, ProxyChain.
      (partial: per-protocol `Settings.core_map` + per-profile `core_choice` for Xray/sing-box,
      resolver in backend/config, Settings UI mapping; third-party engine binaries not built.)
- [x] Full config **template** support (custom Xray/sing-box template JSON merged into generated
      config) and "export full client config" to file/clipboard.
- [x] Policy groups (selector / url-test / fallback / load-balance with test URL + interval),
      generated manually or automatically, usable as outbound/routing target.
      (sing-box fallback/load-balance approximate as ordered selector; Xray uses routing balancers.)
- [x] Proxy chains: dialer proxy / `detour` linking profile A through profile B ("previous/next
      proxy remarks" fields).
- [x] Region grouping: group by region, generate policy group from a region, regional presets.

### 3.2 Transport & connection tuning (global, then per-profile override)

- [x] **Mux** — Xray: `concurrency`, `xudpConcurrency`, `xudpProxyUDP443`
      (reject/skip/allow); sing-box: `protocol` (h2mux/smux/yamux), `max_connections`, `padding`.
      (global Settings UI + `Profile.transport` override in model/config/backend; per-profile
      editing UI awaits 3.6.)
- [x] **TLS fragmentation** — `enable`, `packets` (`tlshello` or `1-1`..`1-5`), `lengths`
      (`50-100`), `delays` (`10-20`), `maxSplit`, plus final-fragment split at packet tail.
      (Xray `finalmask.tcp` fragment with legacy `length`/`delay` + final freedom outbound;
      sing-box emits boolean `tls.fragment` and route-options final split; packet/length/delay
      tuning is Xray-only because sing-box 1.13 only accepts a boolean.)
- [x] **KCP tuning** — `mtu` (1350), `tti` (50), `uplinkCapacity` (12), `downlinkCapacity` (100),
      `cwndMultiplier` (1), `maxSendingWindow` (2097152).
      (Xray `kcpSettings` only; sing-box has no mKCP transport.)
- [x] **gRPC tuning** — `idleTimeout` (60), `healthCheckTimeout` (20),
      `permitWithoutStream` (false), `initialWindowsSize` (0).
      (Xray emits all four; sing-box maps timeouts/permitWithoutStream; `initial_windows_size`
      and gRPC User-Agent are not supported by sing-box 1.13.)
- [x] **Happy Eyeballs** — `tryDelayMs` (250), `prioritizeIPv6`, `interleave`,
      `maxConcurrentTry` (4); requires `UseIP` domain strategy.
      (Xray full `sockopt.happyEyeballs` + `UseIP`; sing-box maps enable/delay to hybrid
      `network_strategy`/`fallback_delay` and skips when local binding is set; no
      interleave/maxConcurrentTry/IPv6-priority equivalents.)
- [x] **Hysteria** — global bandwidth `upMbps` / `downMbps` defaults (100/100) and
      `hopInterval` (30 s) for port hopping.
      (sing-box Hysteria2 outbound; Xray single builder has no Hysteria2 outbound.)
- [x] **Local binding** — `SendThrough` outbound IPv4 address, `BindInterface` interface name
      (multi-homed hosts; Linux/macOS mainly under TUN).
      (Xray `sendThrough` / `sockopt.interface`; sing-box `inet4_bind_address` /
      `bind_interface`; skipped for loopback/detour outbounds.)
- [x] **Defaults** — default TLS fingerprint (`DefFingerprint`), default `User-Agent`
      (`DefUserAgent`, raw/ws/gRPC/XHTTP).
      (sing-box gRPC has no `user_agent` field; Xray covers raw-header/ws/gRPC/XHTTP.)
- [x] **Sniffing** — enable/disable, destination override types, `routeOnly`.
      (Xray `inbound.sniffing` complete; sing-box 1.13 route `sniff` sniffer list covers
      http/tls/quic only — `fakedns`/`routeOnly` are Xray-only.)
- [x] **Pre-resolve server domains** flag; `EnableCacheFile4Sbox` (rule-set cache).
      (Pre-resolve runs at link/subscription import with the system resolver and keeps
      SNI/Host; per-subscription custom resolver stays in 3.8. `cache_file` toggle is wired
      to sing-box pool/single `experimental.cache_file`.)
- [x] **IPv6** enable toggle.
      (off: Xray `sockopt.domainStrategy=UseIPv4`; sing-box local DNS resolver with
      `ipv4_only` + reject IPv6 route rule.)
- [ ] Complete WireGuard `dns` field end-to-end.
      (partial: `Profile.dns`, v2rayN `WgDns` import, `dns=` link parsing and inspector are
      done; sing-box 1.13 WireGuard endpoint rejects a `dns` field, so single-profile configs
      emit DNS servers detoured through the endpoint instead; pool per-profile DNS and Xray
      WireGuard outbound are not implemented.)

### 3.3 Routing rules

- [x] Rule model (persisted) + full rule editor:
  - rule type: `routing` / `dns` / `all`;
  - conditions (AND): domains (full / suffix / keyword / regex / geosite), IP
    (CIDR / geoip / `ext:`), port list/ranges, network (tcp/udp), protocol/sniffed protocol,
    inbound tag (`socks`, `socks2`, `socks3`, `tun`), process name, `source`/source port;
  - action/outbound tag (named selector, direct, block, profile remark or policy group).
  (Routing/all rules emit into both core route tables; DNS-type rules persist/edit/import but
  DNS-only emission lands with the 3.4 DNS generator. `ext:` matching is Xray-only and
  process-name matching is sing-box-only.)
- [x] Built-in rule sets: active rule list, add/remove/reorder, enable/disable, set default,
      import from clipboard/file/URL, export selected rules, routing rule details window.
      (Dedicated Routing modal from the sidebar/Settings; text-line or JSON import/export;
      URL import runs on a backend worker in live mode.)
- [x] Geo sources: `GeoSourceUrl` (geoip.dat/geosite.dat), `SrsSourceUrl` (sing-box rule-set),
      `RouteRulesTemplateSourceUrl`, geo/rule-set auto-update interval (hours), regional presets
      (Default / China / Iran / Russia) with built-in rule templates.
      (Update action + interval scheduler download into `<config>/geo`; sing-box configs
      reference remote `.srs` URLs. Downloads use direct HTTP, not the local proxy.)
- [x] Domain strategy per core: Xray `AsIs` / `IPIfNonMatch` / `IPOnDemand`; sing-box
      equivalent (prefer_ipv4/prefer_ipv6/ipv4_only/ipv6_only).
      (Also Xray freedom `AsIs`/`UseIP`/`UseIPv4`/`UseIPv6` and a sing-box outbound resolve
      strategy via `route.default_domain_resolver` plus a resolve rule.)
- [x] Selectable final outbound (selector / direct / block; named profile remark or policy
      group also resolves when present) instead of always `proxy`.
- [x] Per-inbound tagging and rules targeting `tun`, local port, second port, LAN port.
      (Main mixed inbound is `socks`, optional second port is `socks2`, LAN mixed port is
      `socks3`; TUN itself is covered in 3.5 and rules may already target `tun`.)
- [x] Custom rule-set paths (`LvCustomRulesetPath4Singbox`) and custom Xray rule files.
      (sing-box accepts a local `.srs`/source file or folder; Xray appends rules from a JSON
      rule file, either raw Xray routing rules or the Bifrost rule format.)

### 3.4 DNS settings

- [x] Basic mode: use system hosts, add common hosts, hosts table (`domain ip…` per line),
      Direct/Domestic DNS, Remote DNS, Bootstrap DNS, direct expected IPs validation.
      (`DnsSettings` with serde defaults; hosts parse standard `/etc/hosts` and domain-first
      lines; Xray `expectedIPs` and sing-box response `ip_cidr`/`rule_set` validation for
      regional `geoip:<region>` geosite rules; UI validates hosts/expected IPs/CIDRs.)
- [x] FakeIP: enable, global fake IP, IPv4 range (`198.18.0.0/15`), IPv6 fake IP + range
      (`fc00::/18`).
      (Xray `fakedns` pools + `fakedns` name server + sniff dest override; sing-box `fakeip`
      server, global inverted-filter rule, per-proxy-rule fakeip, IPv6 range dropped while
      AAAA is blocked; Xray pool size derived from CIDR.)
- [ ] Query controls: block AAAA, block binding query, block SVCB/HTTPS (ECH/HTTP3), serve stale,
      parallel query, direct/proxy/dial resolution strategies (`Strategy4Freedom`,
      `Strategy4Proxy`, `Strategy4ProxyDial`), Happy Eyeballs toggle.
      (partial: AAAA blocking, SVCB/HTTPS query blocking via types 64/65, strategies and the
      shared Happy Eyeballs toggle (reuses Settings `happy_eyeballs` instead of duplicating)
      are implemented; `serve_stale` and `parallel_query` emit for Xray only because local
      sing-box 1.13.19 rejects the newer `optimistic`/`evaluate`/`respond` schema fields
      (raw sing-box JSON covers newer cores). Xray only issues A/AAAA queries so
      SVCB/HTTPS blocking is inherently on there.)
- [x] Advanced mode: raw Xray `dns` object / sing-box `dns` object editor, DNS rules list
      sharing the routing rule model, import default DNS config.
      (Raw per-core JSON overrides the basic section for that core and is validated on save;
      `Import default` renders the current basic settings as pretty JSON; DNS/All rules are
      listed/toggled/deleted in the DNS modal and edited in the shared Routing editor; `all`
      rules emit into both route and DNS tables.)
- [x] Emit DNS section in `build_singbox_pool`, `build_singbox_single`, `build_xray_single`.
      (Emitted via the `_with_settings` paths used by the engine/backend/export, including
      policy groups; custom full-config profiles keep their own embedded DNS. Disabled by
      default so existing generated configs are unchanged; validated with local sing-box
      1.13.19 `check` and Xray 26.7.28 `run -test`.)

### 3.5 TUN & system integration

- [x] TUN mode: enable, stack (`gvisor` / `system` / `mixed`), MTU (9000), auto-route,
      strict-route, Xray-route-only vs sing-box TUN (legacy protect), IPv4/IPv6 addresses,
      ICMP routing policy, auto system DNS to gateway, TUN DNS mode, route exclude addresses.
      (`TunSettings` persisted/validated in the TUN & system modal; sing-box 1.13 emits the
      current `tun` inbound schema with `address`, `stack`, `mtu`, `auto_route`,
      `strict_route`, `auto_redirect`, `route_address`, `route_exclude_address`, optional
      `platform.http_proxy`, hijack-dns and ICMP policy route rules; `tun` inbound tag works
      with 3.3 routing rules. Xray has no native TUN inbound, so `xray_route_only` (legacy
      protect-style route-only mode) launches a companion sing-box TUN front-end forwarding
      to the local mixed/Xray inbound while native mode warns and skips TUN for Xray profiles;
      configs validated with local sing-box 1.13.19 `check` and Xray 26.7.28 `run -test`.
      Auto system DNS gateway rewrite is implemented via `resolvectl` on Linux and `netsh`
      on Windows; macOS relies on the hijack-dns rule only.)
- [x] System proxy modes: set / clear / leave unchanged, PAC mode + custom PAC path,
      custom system-proxy script path, exceptions list, not-proxy-local-addresses,
      advanced protocol; Windows registry / macOS `networksetup` / KDE+GNOME backends.
      (`SystemProxySettings` persisted/validated; GNOME `gsettings` manual/PAC, KDE
      `kwriteconfig6/5/…` `kioslaverc`, macOS `networksetup` per-service and Windows
      WinINET registry `reg add/delete` command plans are unit-tested; custom script is
      invoked with `set 127.0.0.1 <port>` / `clear`; `BIFROST_NO_SYSTEM_PROXY=1` still
      no-ops. KDE/GNOME runtime execution is untested without touching the real session;
      macOS/Windows code is cfg-gated and runtime-unverified on Linux.)
- [x] Start on boot / auto-run, restart with elevated privileges (UAC), Windows UWP loopback.
      (Linux `~/.config/autostart/bifrost.desktop` write/remove is tested in a temp dir;
      macOS LaunchAgent plist and Windows HKCU `Run` command builders are unit-tested and
      cfg-gated; `BIFROST_NO_AUTOSTART=1`/`BIFROST_AUTOSTART_DIR` test guards. Elevated
      restart uses `pkexec` / PowerShell `Start-Process -Verb RunAs` / `osascript`;
      UWP loopback uses `CheckNetIsolation.exe LoopbackExempt` via PowerShell on Windows
      only (cfg-gated, runtime-unverified on Linux); macOS/Windows runtime paths untested.)
- [x] Tray icon: hide to tray on close, auto-hide on startup, macOS show-in-dock,
      tray menu (switch server, mode, quit), single-instance behaviour.
      (Implemented with Rune's `Tray`/`AppHandle`/`on_close_request`/`on_reopen` APIs:
      persisted `TraySettings`, show/connect/server switcher/system-proxy & TUN toggles/quit
      menu rebuilt from snapshots, hide-on-close defers close and hides the window,
      auto-hide at startup, macOS `set_dock_icon`, persisted single-instance honoured before
      window creation and second launches reopen the window. Headless render verified;
      live tray requires a StatusNotifier host on Linux (GNOME needs an extension) and the
      real desktop tray/macOS hooks were not exercised in this headless environment.)

### 3.6 Servers & profiles management

- [x] Manual **Add/Edit server** dialog for every protocol (VLESS, VMess, Trojan, SS, SOCKS,
      HTTP, Hysteria2, TUIC, WireGuard, AnyTLS, Naive, Custom, MASQUE) — `ServerDraft` maps every
      listed protocol's remarks/address/port/credentials/transport/security fields to/from
      `Profile`, validates through `prepare_manual_profile` + `validate_profile_basic`/custom JSON
      validation, edits existing profiles with stable ids and clears stale `raw_link`; backend
      `add_profile`/`update_profile`/`save_profile` reject duplicates with readable errors and
      restart the engine when an active profile's connection fields change. MASQUE is stored and
      listed (connects via Custom/third-party core); Custom profiles validate JSON and derive
      endpoint/core.
- [x] Clone profile; edit remarks; move to group; move up/down/top/bottom.
      (`Backend::clone_profile`, `rename_profile`, `move_profiles_to_group`,
      `reorder_profiles`; reorder stays within the profile's own group and preserves other
      groups; inspector Edit/Clone/Rename buttons plus backend APIs.)
- [x] Multi-select + batch actions (select all, test, move, delete, export, sort).
      (Connections toolbar Select mode adds row checkboxes; batch bar offers select all/clear,
      TCP/real test, move-to-group menu, up/down/top/bottom, export share links to clipboard,
      delete; sort by test result is in the Test menu. Single-click inspect and double-click
      connect are preserved in both modes.)
- [x] Drag-and-drop sorting toggle.
      (Persisted `ViewSettings.drag_sort`; row drag payloads reorder via
      `move_profile_before` when released on another row; off by default.)
- [x] Sorting & filtering: remarks regex filter bar (Enter to run), sort by test result,
      remove duplicates, remove insecure configs, remove invalid by test result, keep older
      entries when deduplicating.
      (Case-insensitive `regex` crate filter; invalid patterns show an inline warning and fall
      back to literal substring matching. Sort fastest/slowest, remove duplicates, remove
      insecure (`allow_insecure` or missing TLS on TLS protocols), remove failed-by-test entries
      in the Test menu; `Settings.keep_older_on_dedupe` defaults `true` (existing/oldest entry
      kept, matching historic import behaviour), `false` keeps newest; duplicate removal protects
      the active profile, merges stats and remaps selection.)
- [ ] Configurable columns: Protocol/Type, Remarks, Address, Port, Network, Security,
      Subscription, Delay, Speed, IP info, Today up/down, Total up/down, custom columns;
      frozen column count, auto-fit column width, hide IP-info column, grid orientation,
      row heights, window size persistence.
      (partial: all 12 built-in columns are toggleable and persisted in `ViewSettings`;
      hide-IP-info, auto-fit widths, vertical list / horizontal card grid, compact/standard/
      comfortable row heights and debounced window-size save/restore are implemented. Frozen
      column count is persisted/clamped but not rendered as sticky horizontally-scrolled
      columns; custom expression columns are not implemented.)
- [x] Current-connection info lookup (IP API URL: country/ASN/IP) shown per profile/status.
      (Explicit inspector "Look up IP" action queries `Settings.ip_api_url` through the local
      mixed proxy while connected; response parser handles ipinfo/ip-api/ip.sb shapes and is
      unit-tested against a local mock server — no default/automatic network calls. IP info is
      shown in the inspector and optional list column.)
- [x] Per-profile traffic statistics: enable statistics, today up/down, total up/down,
      clear all statistics (sing-box Clash API can track per-tag via `/connections`).
      (Engine parses `/connections` records with chains and diffs per-connection upload/download
      deltas into `EngineEvent::ProfileTraffic`; backend accumulates `ProfileStats` today/total
      per profile when `Settings.stats_enabled`, throttled persistence every 5s plus final flush,
      live per-profile speeds for the active profile, inspector TRAFFIC section and Today/Total
      list columns, and Clear statistics in Settings/View. Attribution covers the sing-box pool
      Clash API; Xray single-profile connections do not expose per-profile chain stats.)

### 3.7 Testing & measurement

- [x] Download **speed test** (`SpeedTestUrl`, `SpeedTestTimeout`, page size), concurrent
      multi-test (`MixedConcurrencyCount`), "fast real ping" URL (`SpeedPingTestUrl`).
      (`Settings.speed_test_url`, `speed_test_timeout_ms`, `speed_test_page_size_kb`,
      `speed_ping_test_url` and `mixed_concurrency_count` (default 10); per-profile
      `SpeedState` alongside delays with Testing/Ok/Failed timeout results; isolated transient
      sing-box/Xray probes per profile strip TUN, extra inbound ports, cache file and routing
      rules so live engine state is untouched; HTTP download capped at the page size through
      the probe proxy; local mock HTTP server tests cover measurement, cap and timeout.
      `speed_ping_test_url` overrides the real-delay probe URL when set, otherwise `test_url`
      is used as before.)
- [x] **UDP delay test** (`UdpTestTarget`, e.g. `ntp:pool.ntp.org`).
      (`Settings.udp_test_target` supports `ntp:host[:port]`, `host:port` and bracketed IPv6;
      a direct UDP probe helper plus a SOCKS5 UDP ASSOCIATE client measure NTP/echo probes
      through each profile's isolated transient core into per-profile `UdpState`; Test menu,
      batch bar and inspector actions expose it; local mock UDP and SOCKS5 servers test
      parsing, validation, timeout, failure and round-trip timing.)
- [x] Configurable test concurrency, per-test timeout, quick test presets.
      (`Settings.real_test_concurrency` default 10, `tcp_test_concurrency` default 32 and
      `mixed_concurrency_count` default 10 replace hard-coded 12/6/32 worker limits; TCP,
      real, speed and UDP batches honour them. `test_timeout_ms` covers TCP/real/UDP,
      `speed_test_timeout_ms` covers downloads; Settings has Fast/Balanced/Thorough quick
      presets persisted as `test_preset` and validates worker counts 1–128, timeouts
      500–60000 ms, page size 1–65536 KB and URLs/targets on save.)
- [x] Sort by test result; auto-test after subscription update; auto-remove invalid;
      auto-sort after test; remove invalid from results.
      (Sort by result existed in 3.6; 3.7 adds default-off workflow toggles in Settings:
      `auto_test_after_update` runs a TCP test on new connections after fetches,
      `auto_remove_invalid`, `auto_sort_after_test` (per group, stable) and
      `remove_invalid_from_results` run when a test batch completes; the Test menu also has
      Clear invalid results / Clear results and backend exposes `remove_invalid_results`.
      Backend integration tests cover auto-test+sort, auto-remove and result clearing against
      a local mock subscription server.)

### 3.8 Subscriptions

- [x] Per-subscription settings editor: remarks, URL(s) (comma/newline-separated and merged),
      enabled/disabled update, sort order, User-Agent override, remarks regex filter
      (case-insensitive include-only filter on imported profile remarks), convert target,
      memo, extra HTTP headers JSON (object; values override default Accept/User-Agent and are
      sent to the conversion service too), pre-resolve domains (per-sub override of the global
      setting). `SubscriptionEdit` + `Backend::update_subscription_settings` validate name,
      URL list, regex, headers JSON and conversion target; the Rune Edit subscription dialog
      mirrors the existing OpenCode/Rune form style. Multi-URL fetches parse and merge each
      profile list, dedupe and apply metadata from the first response.
- [x] Subscription conversion service URL (`Settings.sub_convert_url`, supports v2rayN's
      `{0}` placeholder and plain service URLs) + `Subscription.convert_target`
      (off/v2ray/clash/mixed/ss/singbox, appended as `target=` unless present). With the
      conversion URL/target unset the existing direct plain/Base64/Clash parser path is
      unchanged.
- [x] Update subscriptions via running proxy (`Settings.sub_update_use_proxy`, per-action
      `refresh_subscription_with_proxy`, Edit dialog "Update via proxy" button and row action).
      Requests go through `http://127.0.0.1:<mixed_port>` when the engine is running and fail
      cleanly with a notice/last_error without network access when disconnected; direct fetch
      remains the default. Update current group only via the connections header refresh action
      and per-sub row refresh vs Update all.
- [x] Update workflow: `Settings.sub_update_selected_groups` (checked groups in Settings,
      empty = all enabled), use proxy, auto-test after update, auto-remove invalid after test
      and auto-sort after test — reusing the 3.7 workflow toggles/backend hooks rather than
      duplicating settings; scheduler and Update all honour enabled/selected groups/proxy.
- [x] Collapse/expand groups (`Subscription.collapsed`, persisted; Connections group header
      toggle and Subscriptions row toggle), group ordering (`Subscription.sort` + backend
      `reorder_subscriptions` Up/Down/Top/Bottom + row controls + sort field in editor), group
      share/export (copy group share links/Base64 link list from the edit dialog or row action,
      `Backend::export_group_links`).

### 3.9 Import, export, sharing, backup

- [ ] Import from clipboard one-click (dialog paste exists), **QR scan** from screen/image.
      (partial: one-click `Add → Import from clipboard` decodes share links and falls back to a
      clipboard QR image; QR scanning from an image file (`Scan QR image…`) and clipboard
      screenshots (`Scan QR from clipboard`) uses pure-Rust `rqrr` + `image` and is tested
      encode→PNG→decode; an interactive full-screen capture overlay is not implemented because
      Rune has no screen-grab API — copy a screenshot to the clipboard or save an image instead.)
- [x] QR code display for sharing a profile / subscription.
      (pure-Rust `qrcodegen` encoder in `bifrost_core::qr`, rendered as RGBA `Pixels` in the
      Share modal; profile and subscription QR plus copy link / Base64 / export actions.)
- [x] Export: share link, base64-encoded share links, v2rayN internal URI, full client config
      (file + clipboard), all profiles.
      (Export dialog with Share links / Base64 / v2rayN internal URI / Full config formats,
      preview, clipboard copy, private file write, native file picker + path input; selected
      batch, single inspector profile, subscription group and all-profiles entry points.
      v2rayN internal URI is best-effort `v2rayn://<configtype>/<url-safe-base64 ProfileItem
      JSON with ConfigVersion 4>` matching v2rayN's `InnerFmt`; SSR/Hysteria v1/Custom are
      skipped because v2rayN has no matching `EConfigType`.)
- [x] Local backup & restore (file) and remote backup/restore via **WebDAV**
      (URL, username, password, directory, connection test).
      (`bifrost_core::backup` versioned envelope (raw state JSON accepted) with validation and
      private 0600 files; restore requires confirmation with Merge (default, additive, keeps
      current settings) or Replace (overwrites state and stops the running core); WebDAV uses
      the existing blocking reqwest stack with MKCOL/PUT/GET/DELETE, Basic auth, 20 s timeout,
      probe-file connection check and a background UI worker; credentials live in settings,
      are sent only as auth headers and never appear in errors/notices; local mock WebDAV
      server tests cover check/PUT/GET/auth errors.)
- [x] Reset configuration / open storage folder.
      (Settings → Data Reset… with confirmation clears profiles, subscriptions, policy groups
      and settings and stops the core; Open folder uses Rune's `Tx::open_path` portal in the
      UI plus a cfg-gated platform command helper `storage::open_folder` (xdg-open / open /
      explorer) with unit-tested plans.)

### 3.10 UI, logging & app settings

- [x] Log viewer: core log level (`debug`/`info`/`warning`/`error`/`none` + sing-box levels),
      enable file logging, GUI log tab with filter regex and auto-refresh.
      (`LogSettings { level, to_file }` persisted/validated; `debug/info/warn/error/none`
      maps to sing-box `debug/info/warn/error/panic` and Xray
      `debug/info/warning/error/none` in generated configs; `to_file` off discards child
      stdout/stderr instead of writing `logs/core.log`; sidebar **Logs** modal shows app log
      and a bounded core log tail (`read_log_tail`, 128 KiB / 2000 lines), regex filter with
      literal fallback on invalid patterns, auto-refresh/pause/refresh, clear app logs and
      truncate `logs/core.log`; focused unit + backend tests cover mapping, tail reading,
      filtering, clearing and persistence. No secrets are written to app logs.)
- [x] Clash-style live views: active connections table (host, rule, chains, upload/download,
      close connection), proxies/groups view, connection/proxy auto-refresh intervals,
      sorting, IPv6 toggle, mixin content.
      (`ConnectionRecord` now parses metadata host/destination IP+port/network/process,
      `rule`/`rulePayload`/`start`; `parse_proxies_body` + `read_proxies` parse groups/members
      and delays; `close_connection`/`close_all_connections` call `DELETE /connections/:id` and
      `/connections`; `switch_proxy` calls `PUT /proxies/:group` for any selector/group.
      Sidebar **Live connections** modal has Connections/Proxies/Mixin tabs, sort by
      host/rule/traffic/chains/age, host/rule/chains filter, close-one/close-all buttons,
      member switching, configurable refresh intervals (`Clash.connections_interval_ms`
      250–10000, `proxies_interval_ms` 500–30000), pause/refresh-now, IPv6 note pointing at the
      existing `ipv6_enabled` toggle (sing-box has no Clash-API IPv6 switch), and a validated
      `clash.mixin_json` object deep-merged into generated sing-box configs after templates.
      Engine monitor emits live connection records; mock HTTP tests cover parsing, switch,
      close and error paths. Clear unavailable state for disconnected/Xray single engines;
      sing-box pool only.)
- [x] UI customization: theme presets, primary color, font family, font size, language/i18n,
      layout orientation, double-click-to-activate toggle (currently always on),
      persisted window geometry.
      (`UiSettings { accent, font_family, font_scale_percent, language }` with safe accent
      presets Default/Ember/Teal/Violet/Green/Amber/Rose, bundled Inter/IBM Plex Mono/System
      font family, 90–125% scale, English + Simplified Chinese key-chrome i18n layer
      (`bifrost::i18n`; sidebar, Settings section headings, new 3.10 dialogs translated, other
      strings fall back to English). `ViewSettings.double_click_activate` persisted and
      honoured by connection rows + View/Settings toggles; vertical/horizontal orientation and
      debounced window geometry persistence retained; startup/tray hooks from 3.5 unchanged.)
- [x] Global hotkeys (activate profile, toggle system proxy, toggle TUN, test, show window)
      plus in-app shortcut for multi-test (Ctrl+E analogue).
      (Rune's pinned checkout exposes `App::global_shortcut_named` and runtime
      `AppHandle::register_shortcut_named`/`unregister_shortcut`; **Keyboard shortcuts** modal
      edits persisted `HotkeySettings { in_app_enabled, global_enabled, bindings }` with
      conflict/format validation. Defaults: Mod+E multi-test (real+speed+UDP), Mod+F search,
      Mod+Shift+C connect toggle, Mod+Shift+N cycle server, Mod+Shift+P system proxy,
      Mod+Shift+T TUN, Mod+Shift+R/D/L/O/H open routing/DNS/logs/live/shortcuts, Ctrl+Alt+B
      show window. In-app shortcuts handled in `main.rs`; when global mode is enabled the app
      registers the global-capable actions (show window, toggle connection, cycle server,
      multi-test, system proxy, TUN) through the OS shortcut API and reports unsupported/
      conflict errors as a toast. Core parser/matcher, conflicts, override persistence and
      Rune key-event adaptation are unit-tested; live desktop global registration was not
      exercised in this headless environment.)
- [x] App update check and core/geo update check (optionally via proxy, pre-release channel).
      (`UpdateSettings` stores configurable GitHub release feed URLs for Bifrost/sing-box/
      Xray (empty disables; default app URL may be private/absent and fails cleanly offline),
      pre-release channel (`releases/latest` → `releases?per_page=10` selection), optional
      local-proxy fetch while connected and `auto_check` placeholder. Updates modal shows
      current app/core versions, checks feeds, displays release notes/URL, downloads matching
      platform assets into `<config>/updates` with size cap and SHA-256 digest verification
      in pure Rust, extracts `.tar.gz/.zip` via system `tar`/`unzip` (or accepts bare binaries),
      and installs only on an explicit **Install…** click (atomic rename + `.bak` backup);
      operations run on background worker threads and update status/errors without blocking
      the UI. Geo/rule-set update reuses the existing 3.3 backend geo download button and
      last-update display. Mock local-HTTP tests cover release/list parsing, version
      comparison, asset selection, checksum verification/failure, download, install backup
      and version output parsing; no real network is used in default tests.)

## 4. Suggested implementation order

1. **Settings model + config generators** — extend `Settings` with routing rules, DNS, mux,
   fragment, sniffing, inbound/TUN/system-proxy and per-sub options; emit them in
   `build_singbox_pool` / `build_singbox_single` / `build_xray_single`.
2. **Profile management** — mostly done in 3.6 (manual add/edit, clone, multi-select, drag/move,
   regex filter, sorting, columns, stats, IP lookup); remaining: custom expression columns and
   sticky frozen column scrolling.
3. **Subscriptions workflow** — per-sub editor, headers/UA/filter/convert, update via proxy,
   post-update auto-test/sort/cleanup.
4. **Testing** — done in 3.7: speed test, UDP test, configurable concurrency, quick presets,
   auto-test/sort/remove-invalid/clear-invalid-results workflow.
5. **Routing & DNS editors** — rule list model + editor, geo files auto-update, DNS basic/advanced.
6. **TUN + system proxy backends** — cross-platform system proxy, TUN settings, tray/autostart.
7. **Import/export** — QR, full-config export, backup/restore local + WebDAV.
8. **Logs/connections UI + app polish** — done in 3.10 (log viewer, Clash connections/proxies/mixin, shortcuts, appearance/i18n, update checks).
