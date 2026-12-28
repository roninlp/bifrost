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

Both platforms still need a proxy core — sing-box 1.13+ and/or Xray 26+ — see
[Quick start](#quick-start). The AppImage embeds everything else, including the UI, fonts and
the OpenCode theme.

Build the same packages locally:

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
  Subscriptions can be updated individually or all at once, renamed or removed; optional
  auto-update runs in the background.
- **Import without a URL** — paste share links into a local group (`Add ▾ → Import links…`),
  or import everything from an existing v2rayN install (`Import from v2rayN`, read-only on
  v2rayN's `guiNDB.db`).
- **Protocols**
  - Sing-box pool: VLESS (Reality, XTLS-Vision, TLS, WS, gRPC, HTTPUpgrade, HTTP), VMess,
    Trojan, Shadowsocks (incl. `obfs-local` / `v2ray-plugin`), Hysteria2 (incl. Salamander
    obfs and port hopping), TUIC, WireGuard, AnyTLS, SOCKS5, HTTP.
  - Xray engine: VLESS Encryption (`mlkem768x25519plus…`), XHTTP / SplitHTTP and
    plain-TCP-header transports (Xray 26).
  - Parsed and shown but not connectable with the bundled cores: ShadowsocksR, Hysteria v1,
    Naive, custom protocols.
- **Connections** — searchable, filterable by subscription, protocol monochrome tags, latency
  readout per row, inspector with transport/security details, copy-link, delete, and
  one-click connect / disconnect. Double-click a row to connect.
- **Latency tests** — direct TCP handshake test for any selection, and a *real* delay test
  that requests the test URL through each connection using transient sing-box/Xray instances.
  Real tests never disturb the active connection.
- **Dual-core engine** — sing-box runs one process holding every sing-box-compatible node as
  an outbound behind a `selector`, controlled through its Clash API: instant switching,
  per-node real-delay tests, live up/down speed and transfer totals. Nodes that need Xray
  (XHTTP, VLESS Encryption) are launched with Xray automatically.
- **Local proxy** — a `mixed` inbound on `127.0.0.1:20808` speaks SOCKS5 and HTTP; copy the
  address from the status strip. Optional system-proxy toggle for GNOME (`gsettings`).
- **Themes** — System / Light / Dark, built on the real OpenCode design tokens
  (`rune-theme-opencode`): Inter + IBM Plex Mono, ember mark, hairline borders, semantic dots
  only where they mean something.

## Screenshots

| Subscriptions | Add subscription |
| --- | --- |
| ![Subscriptions](docs/screenshots/subscriptions-dark.png) | ![Add subscription](docs/screenshots/add-subscription-dark.png) |
| **Import links** | **Settings** |
| ![Import links](docs/screenshots/import-links-dark.png) | ![Settings](docs/screenshots/settings-dark.png) |
| **Empty state** | **Subscription error** |
| ![Empty state](docs/screenshots/empty-dark.png) | ![Subscription error](docs/screenshots/subscription-error-dark.png) |

## Quick start

Requirements:

- Rust 1.99.1 (pinned in `rust-toolchain.toml`; rustup installs it automatically).
- A proxy core — **sing-box 1.13+** and/or **Xray 26+**. Bifrost looks for them, in order, at:
  Settings → Proxy cores path → `BIFROST_SING_BOX` / `BIFROST_XRAY` → `PATH`
  (`sing-box`, `sing_box`, `xray`) → v2rayN's tool folders
  (`~/.local/share/v2rayN/bin/sing_box/sing-box`, `~/.local/share/v2rayN/bin/xray/xray`) →
  `/usr/bin`, `/usr/local/bin`.
- Linux desktop runtime libraries for Rune: `libxkbcommon`, `libwayland-client` (and Vulkan or
  software fallback). Headless rendering needs none.

```sh
cargo run -p bifrost                 # debug build (first build compiles Rune: a few minutes)
cargo build --release -p bifrost     # optimized binary at target/release/bifrost
# headless scenes / snapshots in a release build need: --features tooling
```

Then:

1. Press **Add** (or **Add subscription** on the Subscriptions page), paste a subscription URL
   and optionally a name. Connections load in the background.
2. Pick a server — single-click inspects it, double-click connects. **Connect** in the header
   connects the selected server (or the first one in view).
3. Point apps at `127.0.0.1:20808` (SOCKS5 or HTTP), or enable *System proxy* in Settings on
   GNOME. **Disconnect** stops the core.

Keyboard: `Esc` closes a dialog/menu, clears search, or clears selection; `Ctrl/Cmd+F` focuses
search; `Enter` confirms delete dialogs.

### Data and environment

| | |
| --- | --- |
| Config directory | `$BIFROST_CONFIG_DIR` or `$XDG_CONFIG_HOME/bifrost` or `~/.config/bifrost` |
| Saved state | `state.json` (mode 0600): subscriptions, profiles, settings, active/selected ids |
| Core runtime files | `run/sing-box.json`, `run/xray.json`; `logs/core.log` |
| `BIFROST_SING_BOX`, `BIFROST_XRAY` | Override core binary paths |
| `BIFROST_V2RAYN_DB` | Override v2rayN database detection |
| `BIFROST_NO_SYSTEM_PROXY=1` | Keep the system-proxy helper from touching anything (used by tests) |

Defaults: mixed port `20808`, Clash API `127.0.0.1:20809`, test URL
`https://www.gstatic.com/generate_204`, timeout `5000 ms`, subscription User-Agent
`v2rayN/7.25.6`, auto-update off.

Credentials from subscriptions are stored only in your local `state.json` and handed to your
local core; nothing else is uploaded. The v2rayN import opens `guiNDB.db` read-only and never
modifies it.

## Architecture

```
crates/
  bifrost-core/   pure Rust, no UI dependency
    model.rs         Profile / Subscription / Settings / persisted state
    link.rs          share-link parser (vmess, vless, trojan, ss, ssr, hysteria2, tuic, …)
    subscription.rs  fetch + header parsing + base64 / link-list / Clash YAML decoding
    config.rs        sing-box 1.13 pool/single configs, Xray single configs
    v2rayn.rs        read-only v2rayN SQLite import
    store.rs         atomic state file (0600)
    engine.rs        core discovery, sing-box pool + Clash API, Xray single, tcp/real tests
    backend.rs       thread-safe snapshot + command facade used by the UI
    system_proxy.rs  GNOME gsettings helper
  bifrost/        Rune desktop UI over bifrost-core::Backend
    theme.rs, icons.rs       OpenCode theme + icon catalog
    state.rs, scenes.rs      UI state, backend sync, demo scenes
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
node — printing only aggregate results.

Headless scenes use deterministic synthetic data (never your config):

```sh
# debug build includes --scene / --snap / --tree / --script
BIFROST_CONFIG_DIR=/tmp/bf-demo cargo run -p bifrost -- \
  --scene demo --theme dark --size 1220x800 --scale 2 --snap /tmp/bifrost-dark.png --settle
cargo run -p bifrost -- --list-scenes
```

Scenes: `demo`, `demo-empty`, `demo-subs`, `demo-dialog-sub`, `demo-dialog-import`,
`demo-settings`, `demo-rename`, `demo-confirm-delete`, `demo-disconnected`, `demo-testing`,
`demo-error`, `demo-failed`, `demo-toasts`. Render them light with `--theme light`.

## Known limitations

- ShadowsocksR, Hysteria v1 and Naive links are parsed and listed but cannot be connected by
  the sing-box/Xray config generators.
- Xray-only nodes (XHTTP, VLESS Encryption) run as a single-profile Xray process: switching or
  connecting restarts the core and live traffic totals are not reported for them. Real-delay
  tests still work through a transient Xray probe.
- The system-proxy toggle is implemented for GNOME/Linux via `gsettings`; on other desktops or
  platforms use the local `127.0.0.1:20808` SOCKS5/HTTP endpoint.
- Windows, macOS, iOS and Android targets are not verified here; only the Linux desktop build
  and headless tooling were tested.

## Credits

Built with [Rune](https://github.com/anomalyco/rune) and its `rune-kit` and
`rune-theme-opencode` crates. Icons and theme tokens come from Rune's OpenCode theme. MIT
licensed — see [LICENSE](LICENSE).
