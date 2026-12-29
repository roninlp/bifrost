# Bifrost

[![Build](https://github.com/roninlp/bifrost/actions/workflows/release.yml/badge.svg)](https://github.com/roninlp/bifrost/actions/workflows/release.yml)

A native desktop v2ray/Xray client in the spirit of v2rayN and v2box, built in Rust with
[Rune](https://github.com/anomalyco/rune). Add subscription links, load every server they
carry, inspect and latency-test them, and connect through a local SOCKS5/HTTP proxy — in a
quiet, near-monochrome OpenCode-style interface.

## Download

Tagged releases are built by GitHub Actions (`.github/workflows/release.yml`):

- **Linux x86_64** — `bifrost-linux-x86_64.AppImage` (`chmod +x` and run; needs FUSE, or use
  `--appimage-extract-and-run` on systems without it)
- **Windows x64** — `bifrost-windows-x86_64.zip` (portable; unzip and run `bifrost.exe`)

You can import, organize and edit profiles without installing either proxy core.
When a connection needs a missing core, choose **Find release → Download → Install** or
point Settings at an existing executable. Xray with the route-only TUN front end needs
both cores. See [Quick start](#quick-start) for detection order.

### Updating the AppImage

Keep the AppImage in a writable folder. Open **Updates & cores → Update settings**
from the sidebar, enable **Update AppImage on startup** and save. This is off by default. You can
also check and install a release manually. Proxy-only mode waits for a connection
before the automatic startup check. The running app stays open during installation.

Bifrost stages a newer official release, verifies GitHub's SHA-256 digest and checks
the Rune Ed25519 signature in `latest.json` against its built-in public key. Quit
completely (including the tray) and reopen the same file. The old launcher checks
the signed version, sequence, size, hash and AppImage header again, saves a `.bak`
and atomically replaces the executable. If the new app exits before Rune reports
ready or takes longer than 45 seconds, the launcher restores the original. A
failed release sequence is skipped on subsequent attempts. For manual recovery,
quit and move the `.bak` file back over the AppImage. Rollback covers the executable
only. Custom feeds support version checks only. Automatic updates never install
proxy cores or the system helper.

### Linux TUN helper

For **TUN & system → TUN helper**, install polkit, iproute2 and a system-managed
sing-box at `/usr/bin/sing-box`. Download the matching `bifrost-tun-linux-x86_64`
from this project's release. Have an administrator install it with the following
command after verifying the download.

```sh
sudo install -D -o root -g root -m 0755 bifrost-tun-linux-x86_64 /usr/libexec/bifrost-tun
```

Both executable paths must be root-owned with no symlinks or group/other write
access. Run Bifrost as your normal user. Choose a free interface name starting
with `bifrost`, a mixed port above 1023 and disable the platform HTTP proxy bridge.
The helper uses polkit authorization and runs a separate system sing-box that
forwards to the local proxy. Imported profiles and downloaded cores run as your
user. In DNS hijack mode the helper forwards DNS to 1.1.1.1 over TCP via the proxy.
Automatic gateway DNS needs resolvectl. Closing the control pipe ends the session.

### Protecting saved data

In **Backup & restore → Encryption**, choose **Encrypt saved data** to
protect profiles, subscriptions and settings in `state.json`. This is opt-in. The
local encryption key uses Windows Credential Manager, macOS Keychain or Linux
Secret Service (install libsecret's `/usr/bin/secret-tool` and unlock the keyring).
Generated runtime configs and ordinary exports can still contain readable secrets.

Make a portable backup before moving computers or resetting the keyring. Enter a
password of at least 12 characters in the backup dialog before saving locally or
uploading to WebDAV. Use the same password when validating or restoring. Password
backups use AES-256-GCM and PBKDF2-HMAC-SHA256. An empty field creates a plaintext
backup even when local encryption is on. Keep the password separately. A lost
backup password or local key cannot be recovered by Bifrost.

### Building packages

Build the packages locally. For the smallest AppImage, the release workflow wraps
`appimagetool` to use 1 MiB SquashFS blocks and zstd level 19. A local build with the
tool's defaults can be slightly larger.

```sh
# once: the Rune bundler CLI
cargo install --git https://github.com/anomalyco/rune --rev 146052408d01d631e93a67dfcd00de40037fb40b --locked rune-cli

# Linux AppImage (needs appimagetool on PATH; bundles dist/bifrost-linux-x86_64.AppImage)
APPIMAGE_EXTRACT_AND_RUN=1 rune bundle --package bifrost --format appimage --out-dir dist

# Windows portable zip (run on Windows)
rune bundle --package bifrost --format win-zip --icon crates/bifrost/assets/icon.ico --out-dir dist
```

Packaging metadata lives in `[package.metadata.rune.bundle]` in `crates/bifrost/Cargo.toml`;
the app icon is `crates/bifrost/assets/icon.{svg,png,ico}`.

![Bifrost, dark](docs/screenshots/connections-dark.png)

<p align="center"><img src="docs/screenshots/connections-light.png" alt="Bifrost, light theme" width="100%"></p>

## What it does

- **Subscriptions** — add a subscription URL and Bifrost fetches, decodes and imports every
  connection it contains. Plain link lists, base64 (standard or URL-safe, padded or not) and
  Clash `proxies:` YAML are supported. `subscription-userinfo`, `profile-title` and
  `profile-update-interval` headers populate the usage bar, expiry, name and refresh interval.
  Each subscription has an **Edit subscription** dialog for remarks, one or more URLs
  (comma/newline-separated, fetched and merged), enabled-for-updates toggle, sort order,
  per-subscription User-Agent, remarks regex filter, convert target, memo, extra HTTP headers
  JSON and a pre-resolve override. Optional subscription conversion service (with `{0}`
  template and `target=`) and update-via-local-proxy (with clean failure when disconnected)
  live in Settings; updates can run for one group or all selected/enabled groups, share/export
  links or Base64 lists, reorder groups, and collapse/expand groups persistently. Optional
  auto-update runs in the background and honours enabled/selected groups.
- **Import without a URL** — paste share links into a local group (`Add ▾ → Import links…`),
  one-click import share links from the clipboard (`Add ▾ → Import from clipboard`), scan a QR
  code from an image file or a clipboard screenshot (`Add ▾ → Scan QR image…` / `Scan QR from
  clipboard`, pure-Rust decoder), or import everything from an existing v2rayN install
  (`Import from v2rayN`, read-only on v2rayN's `guiNDB.db`). Interactive full-screen capture is
  not implemented; copy a screenshot to the clipboard or pick an image file.
- **Sharing & export** — the Share modal shows a QR code for any connection share link or
  subscription URL (pure-Rust QR encoder) with copy link / copy Base64 actions. The Export
  dialog covers selected connections, a single inspector profile, a subscription group or all
  profiles as plain share links, a Base64-encoded link list, v2rayN internal `v2rayn://` URIs
  (best-effort `ProfileItem` JSON, ConfigVersion 4) or the full client config JSON
  (clipboard + private file via file picker or path input).
- **Backup & restore** — Open **Backup & restore** from Settings or the sidebar database button.
  **Browse** selects a path. Choose **Save backup** to write a file or **Review restore**
  to preview an import. Each tab keeps its own path. Local backups include profiles,
  subscriptions, settings and policy groups (versioned envelope, 0600 files).
  **Merge** adds missing entries and keeps current settings. **Replace** stops the
  core and preserves local core paths, the proxy script path, update preferences
  and the WebDAV account. Remote backups omit the WebDAV account.
  Use an HTTPS WebDAV endpoint without redirects. HTTP is allowed on loopback only.
  Settings → Data & statistics also has
  **Open folder** for the config directory and **Reset configuration…** with confirmation.
- **Protocols**
  - Sing-box pool: VLESS (Reality, XTLS-Vision, TLS, WS, gRPC, HTTPUpgrade, HTTP), VMess,
    Trojan, Shadowsocks (incl. `obfs-local` / `v2ray-plugin`), Hysteria2 (incl. Salamander
    obfs and port hopping), TUIC, WireGuard, AnyTLS, Naive, SOCKS5, HTTP.
  - Xray engine: VLESS Encryption (`mlkem768x25519plus…`), XHTTP / SplitHTTP and
    plain-TCP-header transports (Xray 26).
  - Custom full JSON configs (Xray or sing-box) imported as profiles and run with the matching
    core; optional JSON config templates merged into generated configs; policy groups and
    proxy-chain detours.
  - Parsed and shown but not connectable with the bundled cores: ShadowsocksR, Hysteria v1,
    MASQUE (use a custom full config or a compatible core for these), custom protocols.
- **Connections** — searchable, filterable by subscription, live remarks regex filter bar
  (Enter to run; invalid patterns warn and fall back to literal matching), protocol monochrome
  tags, latency readout per row, inspector with transport/security details, copy-link, delete,
  edit/clone/rename, and one-click connect / disconnect. Double-click a row to connect.
  Select mode adds multi-select checkboxes and batch actions (select all, TCP/real test, move to
  group, up/down/top/bottom, export share links, delete); opt-in drag-and-drop sorting reorders
  rows. A **View** dialog configures built-in columns (Protocol, Remarks, Address, Port, Network,
  Security, Subscription, Delay, Speed, IP info, Today up/down, Total up/down), hide IP column,
  auto-fit widths, row height (compact/standard/comfortable), vertical list or horizontal card
  grid, drag sorting and saved window size. Custom expression columns and sticky frozen columns
  are not implemented (frozen count is persisted only). Test menu also sorts by test result,
  clears failed results without deleting profiles, and removes duplicates (keep older entries
  is the default setting), insecure profiles or profiles whose test failed. The optional Speed
  column shows download-test results (or live speed for the active connection) with
  Testing/Timeout/Failed states.
- **Manual servers** — Add ▾ → Add server opens an Add/Edit dialog covering VLESS, VMess, Trojan,
  Shadowsocks, SOCKS, HTTP, Hysteria2, TUIC, WireGuard, AnyTLS, Naive, MASQUE and Custom full
  JSON configs, with protocol-specific credentials, transport/security fields, group, core
  override and advanced fields. MASQUE profiles are stored/listed and connect via a Custom config
  or compatible core. Cloning, group moves, reordering and remarks edits are available from the
  inspector and backend APIs.
- **Per-profile traffic statistics & IP info** — optional per-profile today/total up/down
  counters accumulated from sing-box Clash `/connections` chains (shown in the inspector and
  optional list columns; Clear statistics resets all), plus an explicit inspector **Look up IP**
  action using the configurable IP API URL (country/ASN/IP through the active local proxy;
  nothing is queried automatically).
- **Latency, speed & UDP tests** — direct TCP handshake test for any selection, a *real* delay
  test that requests the test URL (or optional fast real-ping URL) through each connection
  using transient sing-box/Xray instances, a **download speed test** (configurable URL,
  timeout, page size; per-profile `SpeedState` result with timeout/failure states), and a
  **UDP delay test** to `ntp:pool.ntp.org` or `host:port` through each connection's SOCKS5 UDP
  relay. All probes use isolated temp configs/ports, strip TUN/extra ports/routing from the
  probe config and never disturb the active connection. Concurrent workers are configurable
  (`MixedConcurrencyCount` default 10 for speed/UDP, plus real/TCP concurrency settings), and
  Settings offers Fast/Balanced/Thorough quick test presets. Test actions are in the Test
  menu, batch bar and inspector (Speed/UDP readouts in the inspector and optional Speed
  column). Optional auto workflow toggles run a TCP test after subscription updates,
  auto-sort each group by result, auto-remove invalid connections, or clear failed results
  after a test batch (all off by default).
- **Dual-core engine** — sing-box runs one process holding every sing-box-compatible node as
  an outbound behind a `selector`, controlled through its Clash API: instant switching,
  per-node real-delay tests, live up/down speed and transfer totals. Nodes that need Xray
  (XHTTP, VLESS Encryption) are launched with Xray automatically.
- **Connection tuning** — Settings → Mux & TLS fragmentation / Transport & dialing covers
  Xray and sing-box mux (protocol, concurrency, XUDP, max connections, padding), TLS
  fragmentation (packets/lengths/delays/maxSplit, final-fragment split), mKCP (Xray),
  gRPC timeouts/window, Happy Eyeballs, Hysteria2 bandwidth + hop interval, local
  binding (send-through IPv4 / interface), default TLS fingerprint and User-Agent, traffic
  sniffing with destination overrides, IPv6, sing-box cache file and import-time server
  domain pre-resolution. Profiles can carry `transport` overrides in state JSON/API.
- **Routing rules** — a dedicated **Routing** window (sidebar or Settings) manages the
  persisted v2rayN-style rule list: rule types `routing` / `dns` / `all`, AND conditions for
  domains (full, suffix, keyword, regex, geosite), IP (CIDR, geoip, Xray `ext:`), port lists
  and ranges, network, sniffed protocol, inbound tag (`socks`, `socks2`, `socks3`, `tun`),
  process name and source IP/port, with an outbound target of `proxy`, `direct`, `block`, a
  profile remark or a policy group. Rules can be added/edited/deleted, reordered,
  enabled/disabled, replaced by Default/China/Iran/Russia presets, and imported/exported as
  text or JSON from clipboard/file/URL. Also configures the final outbound, per-core domain
  strategies (Xray routing/freedom; sing-box router/dial strategies), `GeoSourceUrl` /
  `SrsSourceUrl` / `RouteRulesTemplateSourceUrl` with auto-update interval and manual geo
  update, optional second local port and LAN port, and custom sing-box rule-set / Xray rule
  file paths.
- **DNS** — a dedicated **DNS** window (sidebar or Settings) manages custom DNS for sing-box
  and Xray: system/common hosts plus a `domain ip…` hosts table, Direct/Domestic, Remote and
  Bootstrap DNS, regional Direct expected-IP validation, FakeIP (enable, global, IPv4
  `198.18.0.0/15` and IPv6 `fc00::/18` ranges, filter domains), query controls (block AAAA,
  binding/SVCB/HTTPS queries, serve stale, parallel query, `Strategy4Freedom` /
  `Strategy4Proxy` / `Strategy4ProxyDial`), a Happy Eyeballs toggle sharing the existing
  Settings tuning, and raw Xray/sing-box `dns` JSON editors with default-config import. DNS
  rules share the Routing rule model (`dns` / `all` types) and are listed/toggled/deleted in
  the DNS window; custom DNS is off by default.
- **Local proxy** — a `mixed` inbound on `127.0.0.1:20808` (tag `socks`) speaks SOCKS5 and
  HTTP; optional second local port (`socks2`) and LAN port (`socks3`) can be added in Routing;
  copy the address from the status strip. Optional system proxy with **set / clear / leave
  unchanged** modes, manual or PAC (URL or local file), exceptions list, not-proxy-local
  addresses, custom proxy script, advanced protocol and automatic backends: GNOME
  `gsettings`, KDE `kioslaverc`, macOS `networksetup` and Windows WinINET registry.
- **TUN & system integration** — dedicated **TUN & system** window (sidebar or Settings):
  TUN mode with `gvisor` / `system` / `mixed` stack, MTU (9000), auto route, strict route,
  Linux auto-redirect, IPv4/IPv6 CIDRs, ICMP policy, DNS hijack/gateway/off, auto system DNS
  to gateway, route addresses/excludes and optional platform HTTP-proxy bridge. sing-box
  profiles emit a native sing-box 1.13 `tun` inbound; because Xray has no native TUN inbound,
  **Xray route-only (legacy protect)** launches a companion sing-box TUN front-end that
  forwards into the local mixed/Xray inbound. The same window controls start on boot (Linux
  autostart desktop file, macOS LaunchAgent, Windows Run key), restart with elevated
  privileges on Windows and macOS (UAC / osascript), Windows UWP loopback exemption, the system tray icon
  (hide to tray on close, auto-hide on startup, macOS Dock visibility, tray menu with show /
  connect / server switcher / system-proxy and TUN toggles / quit) and single-instance
  behaviour.
- **Logs** — sidebar **Logs** modal shows the application log and a bounded tail of
  `logs/core.log` (no secrets are written by Bifrost) with a regex filter (invalid patterns warn
  and fall back to literal matching), auto-refresh, pause, refresh and **Clear logs** (also
  truncates the core log). Settings → Logging & live views selects the core log level
  (`debug` / `info` / `warn` / `error` / `none`, mapped to sing-box and Xray names) and whether
  child core stdout/stderr is written to `logs/core.log`.
- **Live Clash views** — sidebar **Live connections** opens Clash API views for the sing-box
  pool: active connections (host/destination, rule, chains, upload/download, per-row close via
  `DELETE /connections/:id`, close all, filter, sort by host/rule/traffic/chains/age), proxy
  groups/member switching (`PUT /proxies/:group`), configurable connections/proxy-group
  refresh intervals and pause/refresh-now, plus a validated sing-box **mixin / override JSON**
  deep-merged into generated configs after templates. Disconnected or single-profile Xray
  sessions show a clear unavailable state. IPv6 remains controlled by the existing IPv6 toggle.
- **Appearance & i18n** — System / Light / Dark plus safe accent presets (Default, Ember, Teal,
  Violet, Green, Amber, Rose), bundled Inter / IBM Plex Mono / System font family, 90–125% font
  scale, English + Simplified Chinese key-chrome translation layer (sidebar, Settings section
  headings, new 3.10 dialogs; untranslated strings fall back to English), persisted layout
  orientation, double-click-to-connect toggle and window geometry.
- **Keyboard shortcuts** — use the keyboard button in the sidebar or **Settings → Tools**.
  Select an action and press a key combination. Press `Esc` to cancel recording or
  `Backspace` to clear the binding. Resolve any conflicts and choose **Save**. Defaults include `Ctrl/Cmd+E`
  multi-test (real + speed + UDP), `Ctrl/Cmd+F` search, `Mod+Shift+C` connect toggle,
  `Mod+Shift+N` cycle server, `Mod+Shift+P` system proxy, `Mod+Shift+T` TUN, `Mod+Shift+R/D/L/O/H`
  for routing/DNS/logs/live views/help and `Ctrl+Alt+B` show window. Optional OS-global
  registration uses Rune's global shortcut API (show window, connect toggle, cycle server,
  multi-test, system proxy/TUN); headless sessions report unavailable.
- **Updates & cores** — Check configurable feeds for Bifrost, sing-box and Xray.
  Official core archives are staged in `<config>/updates` and checked against the GitHub
  SHA-256 digest at download and again on install. Extraction runs in-process and only
  writes expected files, including geo data or the Naive library when present. Each install
  gets its own directory under `<config>/bin`. Downloads show progress and can be
  cancelled. The manager checks the version and tests a generated configuration before
  switching. Select a previous managed version to roll back, remove inactive versions
  or browse for an existing executable. Custom feeds are under **Update settings → Release feeds**. [AppImage updates](#updating-the-appimage)
  have separate controls.
- **Themes** — System / Light / Dark with the OpenCode design tokens
  (`rune-theme-opencode`): Inter + IBM Plex Mono, ember mark, hairline borders, semantic dots
  only where they mean something.

## Screenshots

| Subscriptions | Add subscription |
| --- | --- |
| ![Subscriptions](docs/screenshots/subscriptions-dark.png) | ![Add subscription](docs/screenshots/add-subscription-dark.png) |
| **Import links** | **Settings** |
| ![Import links](docs/screenshots/import-links-dark.png) | ![Settings](docs/screenshots/settings-dark.png) |
| **Updates & cores** | **Keyboard shortcuts** |
| ![Updates and cores](docs/screenshots/updates-dark.png) | ![Keyboard shortcuts](docs/screenshots/shortcuts-dark.png) |
| **Empty state** | **Subscription error** |
| ![Empty state](docs/screenshots/empty-dark.png) | ![Subscription error](docs/screenshots/subscription-error-dark.png) |
| **DNS settings** | **TUN & system** |
| ![DNS settings](docs/screenshots/dns-dark.png) | ![TUN & system](docs/screenshots/tun-system-dark.png) |

## Quick start

Requirements:

- Rust 1.99.1 (pinned in `rust-toolchain.toml`; rustup installs it automatically).
- To connect, install **sing-box 1.13+** and/or **Xray 26+**. Bifrost looks for them, in order, at:
  Settings → Proxy cores path → `BIFROST_SING_BOX` / `BIFROST_XRAY` → `PATH`
  (`sing-box`, `sing_box`, `xray`) → v2rayN's tool folders
  (`~/.local/share/v2rayN/bin/sing_box/sing-box`, `~/.local/share/v2rayN/bin/xray/xray`) →
  `/usr/bin`, `/usr/local/bin`.
- Linux desktop runtime libraries for Rune: `libxkbcommon`, `libwayland-client` (and Vulkan or
  software fallback). Headless rendering needs none.

```sh
cargo run -p bifrost                 # debug build (first build compiles Rune: a few minutes)
cargo build --release -p bifrost     # optimized binary at target/release/bifrost
# headless scenes / snapshots require --features tooling
```

Then:

1. Press **Add** (or **Add subscription** on the Subscriptions page), paste a subscription URL
   and optionally a name. Connections load in the background.
2. Pick a server — single-click inspects it, double-click connects. **Connect** in the header
   connects the selected server (or the first one in view).
3. Point apps at `127.0.0.1:20808` (SOCKS5 or HTTP), or enable *System proxy* in Settings on
   GNOME. **Disconnect** stops the core.

Keyboard: `Esc` closes a dialog/menu, clears search, or clears selection; `Ctrl/Cmd+F` focuses
search; `Enter` confirms delete dialogs; `Ctrl/Cmd+E` runs the multi-test (real delay + speed +
UDP for the connections in view). More in-app and optional OS-global shortcuts are listed and
editable in the **Keyboard shortcuts** dialog (sidebar keyboard icon or Settings).

### Data and environment

| | |
| --- | --- |
| Config directory | `$BIFROST_CONFIG_DIR` or `$XDG_CONFIG_HOME/bifrost` or `~/.config/bifrost` |
| Saved state | `state.json` (mode 0600): subscriptions, profiles, settings (incl. WebDAV), active/selected ids |
| Backups & exports | `backups/bifrost-backup-<ts>.json` and `exports/…` (mode 0600); WebDAV remote file `bifrost-backup.json` |
| Core runtime files | `run/sing-box.json`, `run/xray.json`; `logs/core.log` |
| `BIFROST_SING_BOX`, `BIFROST_XRAY` | Override core binary paths |
| `BIFROST_V2RAYN_DB` | Override v2rayN database detection |
| `BIFROST_NO_SYSTEM_PROXY=1` | Keep the system-proxy helper from touching anything (used by tests) |
| `BIFROST_NO_AUTOSTART=1`, `BIFROST_AUTOSTART_DIR` | Disable autostart changes / redirect Linux autostart dir (tests) |
| `BIFROST_NO_ELEVATION=1`, `BIFROST_NO_TUN_PLATFORM=1` | Disable elevated relaunch / TUN system-DNS platform hook |

Defaults: mixed port `20808`, Clash API `127.0.0.1:20809`, test URL
`https://www.gstatic.com/generate_204`, timeout `5000 ms`, speed test URL
`https://speed.cloudflare.com/__down?bytes=10485760`, speed timeout `10000 ms`, speed page
size `1024 KB`, optional fast real-ping URL empty, UDP test target `ntp:pool.ntp.org`,
mixed/real/TCP concurrency `10/10/32`, quick test preset `balanced`, auto-test/remove/sort/
clear workflow off, subscription User-Agent `v2rayN/7.25.6`, conversion service URL empty,
update via local proxy off, selected update groups empty (= all), auto-update off, sniffing on
(`http,tls`), default TLS fingerprint
`chrome`, Hysteria2 bandwidth `100/100` Mbps with `30 s` port hopping, sing-box
`cache_file` on, IPv6 on, mux/fragmentation off, custom DNS off (Direct `223.5.5.5`, Remote
`1.1.1.1`, Bootstrap `8.8.8.8`, FakeIP ranges `198.18.0.0/15` / `fc00::/18` when enabled),
TUN off (stack `mixed`, MTU `9000`, `172.19.0.1/30` / `fdfe:dcba:9876::1/126`), system proxy
off (detailed mode `set`, manual), tray off and start-on-boot off, keep-older-on-dedupe on,
per-profile statistics off, IP API URL `https://ipinfo.io/json`, list view columns Protocol /
Remarks / Address / Delay with Standard rows, drag sorting off and double-click connect on,
core log level `warn` with file logging on, accent `Default` with Inter at 100% and English UI,
in-app shortcuts on with global shortcuts off, Clash API refresh intervals 1000 ms (connections)
/ 3000 ms (proxy groups) sorted by host with no mixin, update feeds pointing at the GitHub
release API (no automatic checks).

Treat `state.json`, generated core configs, exports and backups as sensitive. They may
contain plaintext credentials. WebDAV uploads include profile and subscription secrets.
Only configure servers and subscription conversion services you trust. The v2rayN import opens `guiNDB.db` read-only and never
modifies it.

## Architecture

```
crates/
  bifrost-core/   pure Rust, no UI dependency
    model.rs         Profile / Subscription / Settings / ViewSettings / ProfileStats / persisted state
    profiles.rs      manual profile validation, dedupe, reorder, sort by result, regex filter helpers
    measure.rs       UDP target parsing, direct/SOCKS5 UDP probes, download speed measurement
    ipinfo.rs        explicit IP API JSON parser + blocking lookup (proxy-aware, mockable)
    dns.rs           DNS settings sanitize/validation, hosts/expected-IP parsing, FakeIP helpers
    link.rs          share-link parser (vmess, vless, trojan, ss, ssr, hysteria2, tuic, …)
    qr.rs            pure-Rust QR encode (qrcodegen) / decode (rqrr + image)
    v2rayn_uri.rs    v2rayN internal v2rayn:// URI export (ProfileItem JSON v4, best effort)
    backup.rs        versioned backup envelope, validation, merge/replace restore, private files
    webdav.rs        WebDAV MKCOL/PUT/GET/DELETE client, connection check, directory/url validation
    storage.rs       cfg-gated open-folder platform command plan
    subscription.rs  fetch + header parsing + base64 / link-list / Clash YAML decoding
    config.rs        sing-box 1.13 pool/single configs, TUN inbound/front-end, Xray single configs
    routing.rs, dns.rs routing rules/presets, DNS sanitize/validation
    tun.rs           TUN validation/sanitization and sing-box tun inbound translation
    v2rayn.rs        read-only v2rayN SQLite import
    store.rs         atomic state file (0600)
    engine.rs        core discovery, sing-box pool + Clash API (/connections records, /proxies groups, close/switch, log tail), Xray single, TUN front-end, TCP/real/speed/UDP tests
    hotkeys.rs       shortcut action table, accelerator parser/matcher, conflict/sanitize helpers
    appimage.rs      Linux x86_64 AppImage detection, release selection and self-update
    updates.rs       GitHub release feed parsing, version compare, asset selection, download/SHA-256 verify, extract/install, core version parsing
    backend.rs       thread-safe snapshot + command facade used by the UI (delays, speed/UDP results, auto workflow, logs, Clash views)
    system_proxy.rs  GNOME/KDE/macOS/Windows system-proxy command planners + apply
    autostart.rs     Linux .desktop, macOS LaunchAgent, Windows Run key autostart
    elevation.rs     pkexec/UAC/osascript relaunch + Windows UWP loopback helper
    tun_platform.rs  auto system DNS to TUN gateway (resolvectl/netsh)
  bifrost/        Rune desktop UI over bifrost-core::Backend
    theme.rs, icons.rs       OpenCode theme + accent/font/scale helpers + icon catalog
    i18n.rs                  key-chrome translation layer (English + Simplified Chinese)
    state.rs, scenes.rs      UI state, backend sync, demo scenes (incl. logs/Clash/shortcuts/updates)
    server_form.rs           manual Add/Edit server draft <-> Profile conversion + validation
    views/                   sidebar, connections, inspector, subscriptions, dialogs, toasts
    demo.rs                  synthetic demo dataset (no real data in the repo)
    assets/                  app icon (svg, png, ico) used by `rune bundle`
docs/
  architecture.md   build contract, verified environment facts, design notes
  rune-research.md  Rune/rune-kit API notes for the pinned revision
  screenshots/      renders of the built-in demo scenes
.github/workflows/release.yml   CI: Linux AppImage + Windows zip, GitHub Release on `v*` tags
.agents/skills/rune, .opencode/skills/rune   Rune agent skill installed from the Rune repo
```

Rune is pinned to `146052408d01d631e93a67dfcd00de40037fb40b` (`rune`, `rune-kit`,
`rune-theme-opencode` all at the same revision). The UI never blocks on I/O: commands mutate
the backend snapshot on worker threads and wake Rune through a `Waker`; `poll` copies the
snapshot only when its revision changes and sleeps when there is nothing to watch.

## Testing and demo scenes

```sh
cargo test --workspace
cargo test -p bifrost-core -- --ignored --nocapture   # live tests: real v2rayN DB (read-only), real nodes
```

The live test imports a local v2rayN database (when present) into a temp directory, runs a
real-delay test on a spread of nodes, connects through the sing-box pool, fetches the test URL
through the local proxy, checks live traffic totals, disconnects, and connects an Xray-required
node — printing only aggregate results. Default tests use local mock HTTP, UDP/NTP and SOCKS5
servers (and optional local-core probes when binaries exist) rather than external networks;
speed/UDP probe isolation is verified with local sing-box configs/temp cleanup.

On Linux, test the real TUN helper without changing host routes. Run as an
unprivileged user with user namespaces, bubblewrap, iproute2, Python 3 and
`/dev/net/tun` available. The script creates an isolated network with a dummy
uplink and checks route restoration after cancellation, disconnect and helper
termination. It simulates the polkit handoff inside the namespace.

```sh
cargo build --locked -p bifrost-core --bin bifrost-tun
scripts/test-tun-helper.sh target/debug/bifrost-tun /path/to/sing-box
```

Headless scenes use deterministic synthetic data (never your config):

```sh
# Enable Rune tooling for --scene / --snap / --tree / --script
BIFROST_CONFIG_DIR=/tmp/bf-demo cargo run -p bifrost --features tooling -- \
  --scene demo --theme dark --size 1220x800 --scale 2 --snap /tmp/bifrost-dark.png --settle
cargo run -p bifrost --features tooling -- --list-scenes
```

Scenes: `demo`, `demo-empty`, `demo-subs`, `demo-dialog-sub`, `demo-edit-sub`,
`demo-dialog-import`, `demo-settings`, `demo-routing`, `demo-dns`, `demo-integration`,
`demo-rename`, `demo-confirm-delete`, `demo-disconnected`, `demo-testing`, `demo-error`,
`demo-failed`, `demo-toasts`, `demo-share`, `demo-export`, `demo-backup`,
`demo-confirm-reset`, `demo-logs`, `demo-core-log`, `demo-clash`, `demo-clash-proxies`,
`demo-clash-mixin`, `demo-clash-unavailable`, `demo-shortcuts`, `demo-updates`, `demo-core-setup`,
`demo-settings-zh`. Render them light with `--theme light`.

## Known limitations

- ShadowsocksR, Hysteria v1 and MASQUE links are parsed and listed but cannot be connected by
  the bundled cores (use a custom full config for core-unsupported protocols). Naive runs on
  sing-box when built with `with_naive_outbound`.
- Xray-only nodes (XHTTP, VLESS Encryption) run as a single-profile Xray process: switching or
  connecting restarts the core and live traffic totals are not reported for them. Real-delay
  tests still work through a transient Xray probe.
- Speed and UDP tests spawn one isolated transient core per tested profile (bounded by the
  configured concurrency), so large batches are heavier than pooled real-delay tests; UDP
  results depend on the profile/core supporting UDP relay and the target answering the probe
  (NTP mode is validated, generic targets use echo).
- System proxy automation has GNOME/KDE/macOS/Windows backends; runtime execution was only
  tested through pure command-plan unit tests on Linux (never touching the real session).
  macOS `networksetup` and Windows registry paths are cfg-gated and unverified on this machine.
- TUN mode needs administrator/root privileges (or `CAP_NET_ADMIN`) to create the interface;
  generated configs were validated with local `sing-box check` and `xray run -test`, but no
  live TUN device was created here. Native sing-box TUN covers sing-box profiles; Xray
  profiles use the companion sing-box **Xray route-only** front-end. Auto system DNS to the
  TUN gateway is implemented for Linux (`resolvectl`) and Windows (`netsh`); macOS relies on
  the hijack-dns rule. The sing-box 1.13 TUN schema uses `address` (not legacy
  `inet4_address`/`inet6_address`).
- Tray, hide-on-close, auto-hide, macOS Dock and elevated relaunch use Rune's desktop APIs and
  are wired into the live app, but this environment is headless, so only the persisted
  settings, tray menu builder, headless scene and command/file builders were exercised. Linux
  tray icons require a StatusNotifier host (GNOME needs an extension). UWP loopback exemption
  is Windows-only; macOS LaunchAgent and Windows Run-key runtime writes are cfg-gated and
  unverified here.
- Routing & DNS: DNS/`all` rules emit into DNS sections only when **Custom DNS** is enabled
  in the DNS window (`all` rules also emit into route tables); geo downloads use direct HTTP
  rather than the local proxy. Xray geo rules and `geoip:` expected-IP validation require
  local geo assets (use the Routing window's **Update geo sources** action). Custom DNS is
  off by default; local sing-box 1.13 has no schema fields for serve-stale or parallel DNS
  racing (emitted for Xray; raw sing-box JSON covers newer cores), and Xray only queries
  A/AAAA so SVCB/HTTPS blocking is sing-box-only. Custom full-config profiles keep the DNS
  object from their own JSON.
- Connection tuning where the local core lacks a field is emitted only where supported:
  sing-box has no mKCP transport, only boolean TLS fragmentation and no `initial_windows_size`
  gRPC window, and its 1.13 WireGuard endpoint has no `dns` field (single-profile configs use
  endpoint-detoured DNS servers instead; the pool does not emit per-profile WireGuard DNS).
- QR scanning supports image files and clipboard screenshots; there is no interactive
  full-screen capture overlay (Rune exposes no screen capture API). v2rayN internal URI export
  is best-effort for `v2rayN` 7.x `ProfileItem` JSON (`ConfigVersion` 4); SSR/Hysteria v1/Custom
  profiles have no v2rayN `EConfigType` and are skipped. WebDAV was tested against a local mock
  HTTP server (MKCOL/PUT/GET/DELETE with Basic auth), not a live third-party server.
- Clash live views (`/connections`, `/proxies`, close/switch) are only available on the
  sing-box pool engine; single-profile Xray connections show an unavailable state. Active
  connections update from the engine monitor (~1 s) and the dialog also polls at the configured
  intervals. IPv6 has no runtime Clash-API switch in sing-box — use the existing IPv6 toggle.
- Keyboard shortcuts: in-app shortcuts and binding matching are tested; OS-global registration
  uses Rune's `AppHandle::register_shortcut_named` and was not exercised on a real desktop
  session here (Wayland's portal / X11 grabs may reject or conflict). Global registration is
  opt-in and currently covers show window, connect toggle, cycle server, multi-test, system
  proxy and TUN.
- The release workflow pins checksums for appimagetool and its type 2 runtime. If either
  upstream continuous build changes, review the new release before updating the checksum.
  Default updater tests use local files and mock HTTP servers.
- Tag the exact workspace version as `vX.Y.Z`. The release job signs the Linux AppImage,
  helper and Windows zip with Rune using the repository secret `BIFROST_SIGNING_SEED`.
  Keep its recovery copy outside the checkout. The embedded trust anchor is
  `crates/bifrost-core/release.pub`. Preserve the increasing Actions run number used
  for the manifest sequence and ship any new trusted key before rotating the signer.
- i18n covers key chrome strings (sidebar, Settings section headings, new 3.10 dialogs) in
  English and Simplified Chinese; the remaining UI text is English. Font family choices are the
  bundled Inter / IBM Plex Mono or the platform `system-ui` family.
- Windows, macOS, iOS and Android targets are not verified here; only the Linux desktop build
  and headless tooling were tested.

## Credits

Built with [Rune](https://github.com/anomalyco/rune) and its `rune-kit` and
`rune-theme-opencode` crates. Icons and theme tokens come from Rune's OpenCode theme. MIT
licensed — see [LICENSE](LICENSE).
