//! Connections page: header, flat status strip, quiet search and the connection list.
//!
//! Monochrome by design: type and hairline surfaces carry the hierarchy; colour appears only as
//! tiny latency/status dots, plain semantic text and the thin ember selection marker.

use bifrost_core::{CoreKind, EngineStatus, ListOrientation, RowHeight};
use rune::{Color, Cursor, DragPayload, El, ScrollSpec, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Menu, MenuItem,
    Placement, Spinner, TextInput,
};

use crate::i18n::t;
use crate::icons as ic;
use crate::state::{DelayView, GroupFilter, ListEntry, MenuKind, State};
use crate::theme;
use crate::views::widgets;

pub fn connections_pane(state: &State, k: &Kit, layer: &mut Vec<El>, narrow: bool) -> El {
    let pad = if narrow { 20.0 } else { 24.0 };
    let mut pane = col()
        .key("connections-page")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(k.c.bg_base);
    pane = pane.child(header(state, k, layer, narrow));
    pane = pane.child(status_strip(state, k, narrow, pad));
    if state.show_search() {
        pane = pane.child(search_row(state, k, pad));
        if state.regex_visible || state.has_regex_filter() || !state.regex_input.text.is_empty() {
            pane = pane.child(regex_row(state, k, pad));
        }
        if state.batch_mode {
            pane = pane.child(batch_bar(state, k, layer, pad));
        }
    }
    pane = pane.child(list_area(state, k, pad));
    pane
}

// ---------------------------------------------------------------------------
// Header
// ---------------------------------------------------------------------------

fn header(state: &State, k: &Kit, layer: &mut Vec<El>, narrow: bool) -> El {
    let pad = if narrow { 20.0 } else { 24.0 };
    let btn = if narrow {
        ControlSize::Regular
    } else {
        ControlSize::Large
    };
    let visible_empty = state.visible_profiles().is_empty();
    let has_profiles = !state.snapshot.profiles.is_empty();
    let can_connect = has_profiles && (state.selected_profile().is_some() || !visible_empty);
    let mut actions = row().gap(6.0).items_center();

    // --- Test split button + menu ----------------------------------------
    let test_open = state.menu == Some(MenuKind::Test);
    let test_btn = Button::new("Test")
        .variant(ButtonVariant::Neutral)
        .control_size(btn)
        .leading_with(|c| icon(&ic::BOLT, 12.0).color(c))
        .disabled(visible_empty)
        .help("TCP latency test for the connections in view")
        .on_press(|s: &mut State| s.test_visible(false))
        .build(k)
        .key("btn-test");
    let test_more = IconButton::new(&ic::CHEVRON_DOWN)
        .variant(IconButtonVariant::Neutral)
        .control_size(btn)
        .label("More test options")
        .help("Real delay test, TCP test, clear results")
        .disabled(visible_empty)
        .expanded(test_open)
        .on_press(|s: &mut State| {
            s.menu = if s.menu == Some(MenuKind::Test) {
                None
            } else {
                Some(MenuKind::Test)
            };
        })
        .build(k)
        .key("btn-test-more");
    let test_menu = Menu::new("menu-test")
        .trigger(test_more)
        .placement(Placement::BottomEnd)
        .min_width(248.0)
        .item(
            MenuItem::new("Real delay test")
                .key("action-real-test")
                .icon(&ic::GAUGE)
                .description("Request the test URL through every connection in view")
                .on_select(|s: &mut State| {
                    s.menu = None;
                    s.test_visible(true);
                }),
        )
        .item(
            MenuItem::new("TCP latency test")
                .key("action-tcp-test")
                .icon(&ic::BOLT)
                .description("Measure a direct TCP handshake to each server")
                .on_select(|s: &mut State| {
                    s.menu = None;
                    s.test_visible(false);
                }),
        )
        .item(
            MenuItem::new("Speed test")
                .key("action-speed-test")
                .icon(&ic::ARROW_DOWN)
                .description("Download the speed test URL through every connection in view")
                .on_select(|s: &mut State| {
                    s.menu = None;
                    s.test_speed_visible();
                }),
        )
        .item(
            MenuItem::new("UDP delay test")
                .key("action-udp-test")
                .icon(&ic::CLOCK)
                .description("Send a UDP probe to the configured target through each connection")
                .on_select(|s: &mut State| {
                    s.menu = None;
                    s.test_udp_visible();
                }),
        )
        .separator()
        .item(
            MenuItem::new("Clear results")
                .key("action-clear-delays")
                .icon(&ic::CLOSE)
                .on_select(|s: &mut State| s.clear_delays()),
        )
        .item(
            MenuItem::new("Clear invalid results")
                .key("action-clear-invalid-results")
                .icon(&ic::CLOSE)
                .description("Remove failed delay/speed/UDP results without deleting connections")
                .on_select(|s: &mut State| s.clear_invalid_results()),
        )
        .separator()
        .item(
            MenuItem::new("Sort by test result (fastest)")
                .key("action-sort-fast")
                .icon(&ic::BOLT)
                .description("Reachable servers first, failures and untested last")
                .on_select(|s: &mut State| s.sort_by_delay(true)),
        )
        .item(
            MenuItem::new("Sort by test result (slowest)")
                .key("action-sort-slow")
                .icon(&ic::BOLT)
                .description("Slowest reachable servers first")
                .on_select(|s: &mut State| s.sort_by_delay(false)),
        )
        .separator()
        .item(
            MenuItem::new("Remove duplicates")
                .key("action-dedupe")
                .icon(&ic::COPY)
                .description("Respects the keep-older-entries setting")
                .on_select(|s: &mut State| s.remove_duplicates()),
        )
        .item(
            MenuItem::new("Remove insecure connections")
                .key("action-remove-insecure")
                .icon(&ic::TRASH)
                .description("Allow-insecure or missing TLS on TLS protocols")
                .on_select(|s: &mut State| s.remove_insecure()),
        )
        .item(
            MenuItem::new("Remove invalid by test result")
                .key("action-remove-failed")
                .icon(&ic::TRASH)
                .description("Delete connections whose latest test failed")
                .on_select(|s: &mut State| s.remove_failed()),
        )
        .open(test_open)
        .on_close(|s: &mut State| s.menu = None)
        .build(k, layer);

    // --- Add split button + menu -----------------------------------------
    let add_open = state.menu == Some(MenuKind::Add);
    let add_btn = Button::new("Add")
        .variant(ButtonVariant::Neutral)
        .control_size(btn)
        .leading_with(|c| icon(&ic::PLUS, 12.5).color(c))
        .help("Add a subscription")
        .on_press(|s: &mut State| s.open_add_sub())
        .build(k)
        .key("btn-add");
    let add_more = IconButton::new(&ic::CHEVRON_DOWN)
        .variant(IconButtonVariant::Neutral)
        .control_size(btn)
        .label("More add options")
        .help("Add subscription, import links, import from v2rayN")
        .expanded(add_open)
        .on_press(|s: &mut State| {
            s.menu = if s.menu == Some(MenuKind::Add) {
                None
            } else {
                Some(MenuKind::Add)
            };
        })
        .build(k)
        .key("btn-add-more");
    let add_menu = Menu::new("menu-add")
        .trigger(add_more)
        .placement(Placement::BottomEnd)
        .min_width(252.0)
        .item(
            MenuItem::new("Add subscription…")
                .key("action-add-sub")
                .icon(&ic::SUBSCRIPTIONS)
                .description("Load servers from a subscription URL")
                .on_select(|s: &mut State| s.open_add_sub()),
        )
        .item(
            MenuItem::new("Add server…")
                .key("action-add-server")
                .icon(&ic::SERVER)
                .description("Manually configure a VLESS, VMess, Trojan, WireGuard profile…")
                .on_select(|s: &mut State| s.open_add_server()),
        )
        .item(
            MenuItem::new("Import links…")
                .key("action-import-links")
                .icon(&ic::LINK)
                .description("Paste share links, one per line")
                .on_select(|s: &mut State| s.open_import_links()),
        )
        .separator()
        .item(
            MenuItem::new("Import custom config…")
                .key("action-import-custom")
                .icon(&ic::LINK)
                .description("Store a full Xray or sing-box JSON config")
                .on_select(|s: &mut State| s.open_import_custom()),
        )
        .item(
            MenuItem::new("Import from clipboard")
                .key("action-import-clipboard")
                .icon(&ic::COPY)
                .description("One-click import of share links (or QR image) from the clipboard")
                .on_select_tx(|s: &mut State, tx: &mut rune::Tx| s.import_from_clipboard(tx)),
        )
        .item(
            MenuItem::new("Scan QR image…")
                .key("action-scan-qr-file")
                .icon(&ic::QR)
                .description("Decode a QR code from a PNG/JPEG/WebP image file")
                .on_select_tx(|s: &mut State, tx: &mut rune::Tx| s.pick_qr_file(tx)),
        )
        .item(
            MenuItem::new("Scan QR from clipboard")
                .key("action-scan-qr-clipboard")
                .icon(&ic::QR)
                .description("Decode a QR code from an image copied to the clipboard")
                .on_select_tx(|s: &mut State, tx: &mut rune::Tx| s.scan_clipboard_qr(tx)),
        )
        .item(
            MenuItem::new("Import from v2rayN")
                .key("action-import-v2rayn")
                .icon(&ic::DOWNLOAD)
                .description("Read servers from a local v2rayN database")
                .on_select(|s: &mut State| {
                    s.menu = None;
                    s.import_v2rayn();
                }),
        )
        .separator()
        .item(
            MenuItem::new("Export all profiles…")
                .key("action-export-all")
                .icon(&ic::DOWNLOAD)
                .description("Share links, Base64 list, v2rayN URI or full config")
                .on_select(|s: &mut State| {
                    s.menu = None;
                    s.open_export_all();
                }),
        )
        .open(add_open)
        .on_close(|s: &mut State| s.menu = None)
        .build(k, layer);

    if let Some(sub) = state.group_sub()
        && sub.kind != bifrost_core::SubKind::Local
        && !state.is_refreshing(&sub.id)
    {
        let gid = sub.id.clone();
        actions = actions.child(
            IconButton::new(&ic::REFRESH)
                .variant(IconButtonVariant::Neutral)
                .control_size(btn)
                .label("Update this group")
                .help("Update only this subscription/group")
                .on_press(move |s: &mut State| s.refresh_subscription(&gid))
                .build(k)
                .key("btn-update-group"),
        );
    }
    actions = actions
        .child(
            row()
                .key("test-group")
                .gap(2.0)
                .items_center()
                .child(test_btn)
                .child(test_menu),
        )
        .child(
            row()
                .key("add-group")
                .gap(2.0)
                .items_center()
                .child(add_btn)
                .child(add_menu),
        )
        .child(el().w(4.0))
        .child(connect_button(state, can_connect, k, btn));

    row()
        .w_full()
        .key("page-header")
        .px(pad)
        .pt(18.0)
        .pb(12.0)
        .gap(12.0)
        .items_center()
        .child(
            col()
                .key("title-block")
                .gap(1.0)
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(state.group_title())
                        .font(theme::sans(20.0, 640.0))
                        .color(k.c.text_base)
                        .w_full()
                        .truncate(),
                )
                .child(
                    text(state.group_subtitle())
                        .font(theme::sans(12.0, 440.0))
                        .color(k.c.text_muted)
                        .w_full()
                        .truncate(),
                ),
        )
        .child(actions)
}

fn connect_button(state: &State, can_connect: bool, k: &Kit, size: ControlSize) -> El {
    match &state.snapshot.engine {
        EngineStatus::Running { .. } => Button::new("Disconnect")
            .variant(ButtonVariant::Neutral)
            .control_size(size)
            .leading_with(|c| icon(&ic::POWER, 12.5).color(c))
            .help("Stop the proxy core and disconnect")
            .on_press(|s: &mut State| s.disconnect())
            .build(k)
            .key("btn-connect"),
        EngineStatus::Starting { .. } => Button::new("Starting…")
            .variant(ButtonVariant::Neutral)
            .control_size(size)
            .disabled(true)
            .leading(Spinner::new().size(12.0).color(k.c.text_muted).build(k))
            .build(k)
            .key("btn-connect"),
        EngineStatus::Failed { .. } => Button::new("Retry")
            .variant(ButtonVariant::Submit)
            .control_size(size)
            .leading_with(|c| icon(&ic::REFRESH, 12.5).color(c))
            .help("Restart the proxy core")
            .on_press(|s: &mut State| s.toggle_connect())
            .build(k)
            .key("btn-connect"),
        EngineStatus::Stopped => Button::new("Connect")
            .variant(if can_connect {
                ButtonVariant::Submit
            } else {
                ButtonVariant::Neutral
            })
            .control_size(size)
            .leading_with(|c| icon(&ic::BOLT, 12.0).color(c))
            .disabled(!can_connect)
            .help("Connect the selected server")
            .on_press(|s: &mut State| s.toggle_connect())
            .build(k)
            .key("btn-connect"),
    }
}

// ---------------------------------------------------------------------------
// Status strip
// ---------------------------------------------------------------------------

fn status_frame(k: &Kit) -> El {
    row()
        .key("status-strip")
        .role("status")
        .w_full()
        .h(42.0)
        .px(12.0)
        .gap(8.0)
        .items_center()
        .radius(8.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_weak)
}

fn status_strip(state: &State, k: &Kit, narrow: bool, pad: f32) -> El {
    let body = match &state.snapshot.engine {
        EngineStatus::Running { core, .. } => running_bar(state, *core, k, narrow),
        EngineStatus::Starting { core, profile } => {
            starting_bar(state, *core, profile.as_deref(), k)
        }
        EngineStatus::Failed { message } => failed_bar(message, k),
        EngineStatus::Stopped => hint_bar(state, k),
    };
    row().w_full().px(pad).pb(12.0).child(body)
}

fn running_bar(state: &State, core: CoreKind, k: &Kit, narrow: bool) -> El {
    let snap = &state.snapshot;
    let t = &snap.traffic;
    let active = snap.active_id.as_deref().and_then(|id| snap.profile(id));
    let name = active
        .map(|p| p.display_name().to_owned())
        .unwrap_or_else(|| "No server selected".to_owned());
    let mut bar = status_frame(k).help(format!("Core: {}", core.label()));
    bar = bar
        .child(widgets::dot(k.c.success.fg, 6.0).key("ss-dot"))
        .child(
            text("Connected")
                .font(theme::sans(12.0, 550.0))
                .color(k.c.text_base)
                .key("ss-state"),
        )
        .child(
            text("·")
                .font(theme::sans(12.0, 450.0))
                .color(k.c.text_faint)
                .key("ss-sep"),
        )
        .child(
            text(name)
                .font(theme::sans(12.5, 550.0))
                .color(k.c.text_base)
                .min_w(0.0)
                .truncate()
                .key("ss-node"),
        );
    if !narrow && let Some(p) = active {
        bar = bar.child(
            text(theme::protocol_tag(p.protocol))
                .font(theme::mono(9.5, 550.0))
                .color(k.c.text_faint)
                .shrink()
                .key("ss-proto"),
        );
    }
    bar = bar.child(el().key("ss-grow").grow(1.0).min_w(4.0)).child(
        row()
            .key("ss-proxy")
            .gap(2.0)
            .items_center()
            .shrink()
            .child(
                text(snap.mixed_addr())
                    .font(theme::mono(11.5, 450.0))
                    .color(k.c.text_muted),
            )
            .child(
                IconButton::new(&ic::COPY)
                    .variant(IconButtonVariant::GhostMuted)
                    .control_size(ControlSize::Mini)
                    .label("Copy proxy address")
                    .help("Copy local proxy address")
                    .on_press(|s: &mut State, tx: &mut rune::Tx| s.copy_proxy(tx))
                    .build(k)
                    .key("copy-proxy"),
            ),
    );
    if !narrow {
        bar = bar.child(widgets::vsep(k, 16.0).key("ss-div")).child(
            row()
                .key("ss-speeds")
                .gap(8.0)
                .items_center()
                .child(
                    text(format!("↓ {}", theme::fmt_rate(t.down_bps)))
                        .font(theme::mono(11.5, 450.0))
                        .color(k.c.text_muted)
                        .key("ss-down"),
                )
                .child(
                    text(format!("↑ {}", theme::fmt_rate(t.up_bps)))
                        .font(theme::mono(11.5, 450.0))
                        .color(k.c.text_faint)
                        .key("ss-up"),
                ),
        );
    }
    bar
}

fn starting_bar(state: &State, core: CoreKind, profile: Option<&str>, k: &Kit) -> El {
    let name = profile
        .and_then(|id| state.snapshot.profile(id))
        .map(|p| p.display_name().to_owned())
        .unwrap_or_else(|| "proxy core".to_owned());
    status_frame(k)
        .child(
            Spinner::new()
                .size(12.0)
                .color(k.c.text_muted)
                .build(k)
                .key("ss-spin"),
        )
        .child(
            text(format!("Starting {}…", core.label()))
                .font(theme::sans(12.0, 550.0))
                .color(k.c.text_base)
                .key("ss-state"),
        )
        .child(
            text(name)
                .font(theme::sans(12.0, 440.0))
                .color(k.c.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .truncate()
                .key("ss-node"),
        )
}

fn failed_bar(message: &str, k: &Kit) -> El {
    status_frame(k)
        .role("alert")
        .child(widgets::dot(k.c.danger.fg, 6.0).key("ss-dot"))
        .child(
            text("Connection failed")
                .font(theme::sans(12.0, 550.0))
                .color(k.c.danger.fg)
                .key("ss-state"),
        )
        .child(
            text(message.to_owned())
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .truncate()
                .key("ss-msg"),
        )
        .child(
            Button::new("Retry")
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .leading_with(|c| icon(&ic::REFRESH, 11.5).color(c))
                .on_press(|s: &mut State| s.toggle_connect())
                .build(k)
                .key("btn-retry"),
        )
}

fn hint_bar(state: &State, k: &Kit) -> El {
    let selected = state.selected_profile();
    let has_selected = selected.is_some();
    if let Some(kind) = selected.and_then(|p| state.missing_core(p)) {
        return status_frame(k)
            .child(widgets::dot(k.c.text_muted, 6.0).key("ss-dot"))
            .child(
                text(format!("{} {}", kind.label(), t("updates.required")))
                    .font(theme::sans(12.0, 500.0))
                    .color(k.c.text_base)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate()
                    .key("ss-state"),
            )
            .child(
                Button::new(t("updates.setup_button"))
                    .variant(ButtonVariant::Neutral)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut State| s.open_core_setup(kind))
                    .build(k)
                    .key("setup-missing-core"),
            );
    }
    status_frame(k)
        .child(widgets::dot(k.c.text_faint, 6.0).key("ss-dot"))
        .child(
            text("Not connected")
                .font(theme::sans(12.0, 500.0))
                .color(k.c.text_muted)
                .key("ss-state"),
        )
        .child(
            text("·")
                .font(theme::sans(12.0, 450.0))
                .color(k.c.text_faint)
                .key("ss-sep"),
        )
        .child(
            text(if has_selected {
                "Press Connect to start the proxy"
            } else {
                "Pick a server and press Connect"
            })
            .font(theme::sans(12.0, 440.0))
            .color(k.c.text_faint)
            .grow(1.0)
            .min_w(0.0)
            .truncate()
            .key("ss-hint"),
        )
        .child(
            text(state.snapshot.mixed_addr())
                .font(theme::mono(11.0, 450.0))
                .color(k.c.text_faint)
                .key("ss-addr"),
        )
}

// ---------------------------------------------------------------------------
// Search row
// ---------------------------------------------------------------------------

fn search_row(state: &State, k: &Kit, pad: f32) -> El {
    let total = {
        let group = state.group_sub_id();
        state
            .snapshot
            .profiles
            .iter()
            .filter(|p| group.is_none_or(|g| p.sub_id.as_deref() == Some(g)))
            .count()
    };
    let shown = state.visible_profiles().len();
    let query = state.query();
    let mut r = row()
        .key("search-row")
        .w_full()
        .px(pad)
        .pb(10.0)
        .gap(10.0)
        .items_center()
        .child(
            el().grow(1.0).min_w(0.0).child(
                TextInput::new(&state.search)
                    .width(None)
                    .placeholder("Search connections")
                    .label("Search connections")
                    .leading_icon(&ic::SEARCH)
                    .on_key(
                        |s: &mut State, ev: &rune::KeyEvent, _tx: &mut rune::Tx| -> bool {
                            if ev.key == rune::Key::Escape && !s.search.text.is_empty() {
                                s.search.clear();
                                true
                            } else {
                                false
                            }
                        },
                    )
                    .on_edit(|s: &mut State| &mut s.search)
                    .build(k)
                    .key("search"),
            ),
        );
    if !query.is_empty() {
        r = r.child(
            text(format!("{shown} of {total}"))
                .font(theme::mono(11.0, 450.0))
                .color(k.c.text_faint)
                .key("search-count"),
        );
    }
    let filtering =
        state.regex_visible || state.has_regex_filter() || !state.regex_input.text.is_empty();
    r = r.child(
        IconButton::new(&ic::FILTER)
            .variant(if filtering {
                IconButtonVariant::Neutral
            } else {
                IconButtonVariant::GhostMuted
            })
            .label("Filter by regular expression")
            .help("Filter remarks by regular expression")
            .expanded(filtering)
            .on_press(move |s: &mut State| {
                s.regex_visible = !filtering;
                if filtering {
                    s.clear_regex_filter();
                }
            })
            .build(k)
            .key("btn-regex"),
    );
    r.child(
        Button::new(if state.batch_mode { "Done" } else { "Select" })
            .variant(if state.batch_mode {
                ButtonVariant::Submit
            } else {
                ButtonVariant::Neutral
            })
            .control_size(ControlSize::Regular)
            .help("Multi-select connections for batch actions")
            .on_press(|s: &mut State| s.toggle_batch_mode())
            .build(k)
            .key("btn-select-mode"),
    )
    .child(
        Button::new("View")
            .variant(ButtonVariant::Neutral)
            .control_size(ControlSize::Regular)
            .leading_with(|c| icon(&ic::SETTINGS, 11.5).color(c))
            .help("Columns, row height, orientation and drag sorting")
            .on_press(|s: &mut State| s.open_view_dialog())
            .build(k)
            .key("btn-view-options"),
    )
}

fn regex_row(state: &State, k: &Kit, pad: f32) -> El {
    let mut row_el = row()
        .key("list-controls")
        .w_full()
        .px(pad)
        .pb(8.0)
        .gap(6.0)
        .items_center()
        .child(
            el().grow(1.0).min_w(0.0).child(
                TextInput::new(&state.regex_input)
                    .width(None)
                    .placeholder("Filter remarks by regular expression · Enter to apply")
                    .label("Remarks regex filter")
                    .leading_icon(&ic::FILTER)
                    .invalid(state.regex_error.is_some())
                    .on_key(
                        |s: &mut State, ev: &rune::KeyEvent, _tx: &mut rune::Tx| -> bool {
                            match ev.key {
                                rune::Key::Enter => {
                                    s.apply_regex_filter();
                                    true
                                }
                                rune::Key::Escape
                                    if !s.regex_input.text.is_empty() || s.has_regex_filter() =>
                                {
                                    s.clear_regex_filter();
                                    true
                                }
                                _ => false,
                            }
                        },
                    )
                    .on_edit(|s: &mut State| &mut s.regex_input)
                    .build(k)
                    .key("regex-filter"),
            ),
        );
    if state.has_regex_filter() {
        let shown = state.visible_profiles().len();
        row_el = row_el
            .child(
                text(format!(
                    "{shown} match{}",
                    if shown == 1 { "" } else { "es" }
                ))
                .font(theme::mono(10.5, 450.0))
                .color(k.c.text_faint)
                .key("regex-count"),
            )
            .child(
                IconButton::new(&ic::CLOSE)
                    .variant(IconButtonVariant::GhostMuted)
                    .control_size(ControlSize::Mini)
                    .label("Clear regex filter")
                    .help("Clear remarks regex filter")
                    .on_press(|s: &mut State| s.clear_regex_filter())
                    .build(k)
                    .key("regex-clear"),
            );
    }
    let mut col_el = col().w_full().child(row_el);
    if let Some(err) = &state.regex_error {
        col_el = col_el.child(
            row().w_full().px(pad).pb(6.0).child(
                text(err.clone())
                    .font(theme::sans(11.0, 450.0))
                    .color(k.c.warning.fg)
                    .w_full()
                    .wrap()
                    .wrap_anywhere()
                    .key("regex-error"),
            ),
        );
    }
    col_el
}

fn batch_bar(state: &State, k: &Kit, layer: &mut Vec<El>, pad: f32) -> El {
    let ids = state.batch_ids();
    let n = ids.len();
    let move_open = state.menu == Some(MenuKind::BatchMove);
    let move_trigger = Button::new("Move to")
        .disabled(n == 0)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Small)
        .help("Move selected connections to a group")
        .on_press(|s: &mut State| {
            s.menu = if s.menu == Some(MenuKind::BatchMove) {
                None
            } else {
                Some(MenuKind::BatchMove)
            };
        })
        .build(k)
        .key("batch-move-trigger");
    let mut move_menu = Menu::new("menu-batch-move")
        .trigger(move_trigger)
        .placement(Placement::BottomStart)
        .min_width(220.0)
        .item(
            MenuItem::new("Ungrouped")
                .key("action-move-ungrouped")
                .icon(&ic::SERVER)
                .on_select(|s: &mut State| s.batch_move_group(None)),
        );
    for (i, sub) in state.snapshot.subscriptions.iter().enumerate() {
        let sub_id = sub.id.clone();
        let label = sub.name.clone();
        move_menu = move_menu.item(
            MenuItem::new(label)
                .key(format!("action-move-group-{i}"))
                .icon(&ic::SERVER)
                .on_select(move |s: &mut State| s.batch_move_group(Some(sub_id.clone()))),
        );
    }
    let move_el = move_menu
        .open(move_open)
        .on_close(|s: &mut State| s.menu = None)
        .build(k, layer);

    let top = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            text(format!(
                "{n} selected · {} in view",
                state.visible_profiles().len()
            ))
            .font(theme::mono(11.0, 500.0))
            .color(k.c.text_base)
            .key("batch-count"),
        )
        .child(el().grow(1.0).min_w(0.0))
        .child(
            Button::new("Select all")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut State| s.select_all_visible())
                .build(k)
                .key("batch-select-all"),
        )
        .child(
            Button::new("Clear")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut State| s.clear_multi_selected())
                .build(k)
                .key("batch-clear"),
        );
    let trigger = |label: &'static str, key: &'static str, kind: MenuKind| {
        let open = state.menu.as_ref() == Some(&kind);
        Button::new(label)
            .control_size(ControlSize::Small)
            .disabled(n == 0)
            .trailing_with(|c| icon(&ic::CHEVRON_DOWN, 10.0).color(c))
            .on_press(move |s: &mut State| s.menu = (!open).then(|| kind.clone()))
            .build(k)
            .key(key)
    };
    let tests = Menu::new("menu-batch-test")
        .trigger(trigger("Test", "batch-test", MenuKind::BatchTest))
        .placement(Placement::BottomStart)
        .item(
            MenuItem::new("TCP latency")
                .key("batch-test-tcp")
                .on_select(|s: &mut State| {
                    s.menu = None;
                    s.batch_test(false)
                }),
        )
        .item(
            MenuItem::new("Real delay")
                .key("batch-test-real")
                .on_select(|s: &mut State| {
                    s.menu = None;
                    s.batch_test(true)
                }),
        )
        .item(
            MenuItem::new("Download speed")
                .key("batch-test-speed")
                .on_select(|s: &mut State| {
                    s.menu = None;
                    s.batch_speed()
                }),
        )
        .item(
            MenuItem::new("UDP")
                .key("batch-test-udp")
                .on_select(|s: &mut State| {
                    s.menu = None;
                    s.batch_udp()
                }),
        )
        .open(state.menu == Some(MenuKind::BatchTest))
        .on_close(|s: &mut State| s.menu = None)
        .build(k, layer);
    use bifrost_core::ReorderAction;
    let mut order = Menu::new("menu-batch-order")
        .trigger(trigger("Reorder", "batch-order", MenuKind::BatchOrder))
        .placement(Placement::BottomStart);
    for (title, key, action) in [
        ("Move to top", "batch-top", ReorderAction::Top),
        ("Move up", "batch-up", ReorderAction::Up),
        ("Move down", "batch-down", ReorderAction::Down),
        ("Move to bottom", "batch-bottom", ReorderAction::Bottom),
    ] {
        order = order.item(
            MenuItem::new(title)
                .key(key)
                .on_select(move |s: &mut State| {
                    s.menu = None;
                    s.batch_reorder(action)
                }),
        );
    }
    let order = order
        .open(state.menu == Some(MenuKind::BatchOrder))
        .on_close(|s: &mut State| s.menu = None)
        .build(k, layer);
    let actions = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .flex_wrap()
        .child(tests)
        .child(move_el)
        .child(order)
        .child(
            Button::new("Copy links")
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .disabled(n == 0)
                .help("Copy share links for selected connections")
                .on_press(|s: &mut State, tx: &mut rune::Tx| s.batch_export(tx))
                .build(k)
                .key("batch-export"),
        )
        .child(
            Button::new("Export…")
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .disabled(n == 0)
                .help("Open export options for selected connections")
                .on_press(|s: &mut State| s.open_export_selected())
                .build(k)
                .key("batch-export-dialog"),
        )
        .child(
            Button::new("Delete")
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .disabled(n == 0)
                .on_press(|s: &mut State| s.dialog = crate::state::Dialog::ConfirmBatchDelete)
                .build(k)
                .key("batch-delete"),
        );

    row().w_full().px(pad).pb(8.0).child(
        col()
            .key("batch-bar")
            .w_full()
            .gap(6.0)
            .px(10.0)
            .py(8.0)
            .radius(8.0)
            .fill(k.c.layer_01)
            .border(1.0, k.c.border_weak)
            .child(top)
            .child(actions),
    )
}

// ---------------------------------------------------------------------------
// List / empty states
// ---------------------------------------------------------------------------

fn list_area(state: &State, k: &Kit, pad: f32) -> El {
    let snap = &state.snapshot;
    let query = state.query();
    let group = state.group_sub();

    if let Some(sub) = group {
        let count = state.count_for_sub(&sub.id);
        if count == 0 {
            if state.is_refreshing(&sub.id) {
                return center_state(fetching_state(sub.name.as_str(), k), k);
            }
            if let Some(err) = &sub.last_error {
                return center_state(error_state(&sub.id, &sub.name, err, k), k);
            }
            if query.is_empty() {
                return center_state(group_empty_state(&sub.id, &sub.name, k), k);
            }
        }
    }

    if snap.profiles.is_empty() {
        if query.is_empty() {
            return center_state(empty_no_connections(k), k);
        }
        return center_state(no_matches(&query, k), k);
    }

    let entries = state.list_entries();
    let has_rows = entries.iter().any(|e| matches!(e, ListEntry::Row(_)));
    let effective_filter = if !query.is_empty() {
        query.clone()
    } else {
        state.regex_applied.clone()
    };
    if !has_rows && !effective_filter.is_empty() {
        return center_state(no_matches(&effective_filter, k), k);
    }

    let mut children: Vec<El> = Vec::with_capacity(entries.len() + 2);
    let mut first_header = true;
    for entry in entries {
        match entry {
            ListEntry::Header {
                title,
                count,
                sub_id,
                error,
                refreshing,
                collapsed,
            } => {
                let mut h = row().w_full().h(32.0).gap(7.0).items_center();
                if !first_header {
                    h = h.pt(6.0);
                }
                first_header = false;
                if let Some(id) = sub_id {
                    let gid = id.to_owned();
                    h = h.child(
                        IconButton::new(if collapsed {
                            &ic::CHEVRON_RIGHT
                        } else {
                            &ic::CHEVRON_DOWN
                        })
                        .variant(IconButtonVariant::GhostMuted)
                        .control_size(ControlSize::Mini)
                        .label(if collapsed {
                            "Expand group"
                        } else {
                            "Collapse group"
                        })
                        .help(if collapsed {
                            "Expand group"
                        } else {
                            "Collapse group"
                        })
                        .on_press(move |s: &mut State| s.toggle_group_collapsed(&gid))
                        .build(k)
                        .key(format!("group-toggle-{}", id)),
                    );
                }
                h = h
                    .child(
                        text(title.to_owned())
                            .font(theme::sans(11.5, 550.0))
                            .color(k.c.text_muted),
                    )
                    .child(
                        text(count.to_string())
                            .font(theme::mono(10.5, 450.0))
                            .color(k.c.text_faint),
                    )
                    .child(el().grow(1.0));
                if refreshing {
                    h = h.child(Spinner::new().size(11.0).color(k.c.text_muted).build(k));
                } else if error {
                    h = h.child(widgets::dot(k.c.warning.fg, 5.0).help("Last update failed"));
                }
                if let Some(id) = sub_id {
                    let id = id.to_owned();
                    h = h
                        .role("button")
                        .cursor(Cursor::Pointer)
                        .help(format!("Show only {title}"))
                        .on_press(move |s: &mut State| {
                            s.page = crate::state::Page::Connections;
                            s.group = GroupFilter::Sub(id.clone());
                        });
                }
                children.push(h.key(format!("group-header-{}", sub_id.unwrap_or("ungrouped"))));
            }
            ListEntry::Row(profile) => {
                children.push(connection_row(state, profile, k));
            }
        }
    }

    let view = &state.snapshot.settings.view;
    let horizontal = view.orientation == ListOrientation::Horizontal;
    // Keep a readable name column. Extra columns scroll together, rather
    // than collapsing every cell to a few characters on smaller windows.
    let mut minimum = 154.0 + pad * 2.0;
    for (shown, width) in [
        (state.batch_mode, 16.),
        (view.drag_sort, 14.),
        (view.show_protocol, 46.),
        (view.show_address, 154.),
        (view.show_port, 42.),
        (view.show_network, 48.),
        (view.show_security, 52.),
        (view.show_subscription, 78.),
        (view.show_delay, 78.),
        (view.show_speed, 88.),
        (view.show_ip && !view.hide_ip_column, 110.),
        (view.show_today, 92.),
        (view.show_total, 100.),
    ] {
        if shown {
            minimum += width + 8.0;
        }
    }
    let content = if horizontal {
        row()
            .w_full()
            .px(pad - 4.0)
            .pb(20.0)
            .gap(8.0)
            .flex_wrap()
            .items_start()
            .children(children)
    } else {
        col()
            .w_full()
            .px(pad - 4.0)
            .pb(20.0)
            .gap(1.0)
            .children(children)
    };
    let list = col()
        .key("connection-list")
        .role("list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_edge_fade(12.0)
        .child(content);
    if horizontal {
        list
    } else {
        row()
            .key("connection-columns")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll_x()
            .child(list.min_w(minimum))
    }
}

fn center_state(body: El, k: &Kit) -> El {
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .justify_center()
        .px(24.0)
        .pb(24.0)
        .fill(k.c.bg_base)
        .child(body)
}

fn empty_no_connections(k: &Kit) -> El {
    col()
        .key("empty-state")
        .max_w(400.0)
        .items_center()
        .child(widgets::brand_mark(26.0, k))
        .child(el().h(14.0))
        .child(
            text("No connections")
                .font(theme::sans(16.0, 600.0))
                .color(k.c.text_base),
        )
        .child(el().h(6.0))
        .child(
            text("Add a subscription or import share links to get started.")
                .font(theme::sans(12.5, 440.0))
                .color(k.c.text_muted),
        )
        .child(el().h(16.0))
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(
                    Button::new("Add subscription")
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Regular)
                        .leading_with(|c| icon(&ic::PLUS, 12.0).color(c))
                        .on_press(|s: &mut State| s.open_add_sub())
                        .build(k)
                        .key("btn-empty-add"),
                )
                .child(
                    Button::new("Import links")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Regular)
                        .leading_with(|c| icon(&ic::LINK, 12.0).color(c))
                        .on_press(|s: &mut State| s.open_import_links())
                        .build(k)
                        .key("btn-empty-import"),
                ),
        )
}

fn no_matches(query: &str, k: &Kit) -> El {
    let shown: String = if query.chars().count() > 30 {
        format!("{}…", query.chars().take(29).collect::<String>())
    } else {
        query.to_owned()
    };
    col()
        .key("empty-search")
        .max_w(420.0)
        .items_center()
        .child(
            text(format!("No connections match “{shown}”"))
                .font(theme::sans(14.0, 550.0))
                .color(k.c.text_base)
                .truncate(),
        )
        .child(el().h(5.0))
        .child(
            text("Try a different name, address, protocol or transport.")
                .font(theme::sans(12.0, 440.0))
                .color(k.c.text_muted),
        )
        .child(el().h(14.0))
        .child(
            Button::new("Clear search")
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Regular)
                .leading_with(|c| icon(&ic::CLOSE, 11.5).color(c))
                .on_press(|s: &mut State| {
                    s.search.clear();
                })
                .build(k)
                .key("btn-clear-search"),
        )
}

fn fetching_state(name: &str, k: &Kit) -> El {
    col()
        .key("empty-fetching")
        .max_w(420.0)
        .items_center()
        .child(Spinner::new().size(14.0).color(k.c.text_muted).build(k))
        .child(el().h(12.0))
        .child(
            text("Fetching connections…")
                .font(theme::sans(14.0, 550.0))
                .color(k.c.text_base),
        )
        .child(el().h(4.0))
        .child(
            text(format!("Downloading and parsing “{name}”"))
                .font(theme::sans(12.0, 440.0))
                .color(k.c.text_muted),
        )
}

fn group_empty_state(id: &str, name: &str, k: &Kit) -> El {
    let target = id.to_owned();
    col()
        .key("empty-group")
        .max_w(420.0)
        .items_center()
        .child(
            text(format!("No connections in “{name}”"))
                .font(theme::sans(14.0, 550.0))
                .color(k.c.text_base)
                .truncate(),
        )
        .child(el().h(5.0))
        .child(
            text("Update the subscription to fetch its server list.")
                .font(theme::sans(12.0, 440.0))
                .color(k.c.text_muted),
        )
        .child(el().h(14.0))
        .child(
            Button::new("Update subscription")
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Regular)
                .leading_with(|c| icon(&ic::REFRESH, 12.0).color(c))
                .on_press(move |s: &mut State| s.refresh_subscription(&target))
                .build(k)
                .key("btn-update-group"),
        )
}

fn error_state(id: &str, name: &str, error: &str, k: &Kit) -> El {
    let target = id.to_owned();
    col()
        .key("group-error")
        .w_full()
        .max_w(450.0)
        .gap(0.0)
        .px(18.0)
        .py(16.0)
        .radius(8.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_weak)
        .child(
            row()
                .key("ge-title")
                .gap(7.0)
                .items_center()
                .child(widgets::dot(k.c.danger.fg, 6.0))
                .child(
                    text(format!("Couldn't update “{name}”"))
                        .font(theme::sans(13.5, 600.0))
                        .color(k.c.text_base)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                ),
        )
        .child(el().h(8.0))
        .child(
            text(error.to_owned())
                .font(theme::sans(12.0, 440.0))
                .color(k.c.danger.fg)
                .w_full()
                .wrap()
                .max_lines(3)
                .key("ge-message"),
        )
        .child(el().h(6.0))
        .child(
            text("The subscription has no connections loaded yet.")
                .font(theme::sans(12.0, 440.0))
                .color(k.c.text_muted),
        )
        .child(el().h(14.0))
        .child(
            row()
                .key("ge-actions")
                .gap(6.0)
                .items_center()
                .child(
                    Button::new("Retry update")
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Regular)
                        .leading_with(|c| icon(&ic::REFRESH, 12.0).color(c))
                        .on_press(move |s: &mut State| s.refresh_subscription(&target))
                        .build(k)
                        .key("btn-retry-sub"),
                )
                .child(
                    Button::new("Manage subscriptions")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press(|s: &mut State| s.page = crate::state::Page::Subscriptions)
                        .build(k)
                        .key("btn-error-manage"),
                ),
        )
}

// ---------------------------------------------------------------------------
// Connection row (flat, typographic)
// ---------------------------------------------------------------------------

/// Payload carried while dragging a connection row (drag-to-sort is opt-in).
#[derive(Clone, Debug)]
pub struct ProfileDragPayload(pub String);

fn network_short(network: &str) -> String {
    match network.trim().to_ascii_lowercase().as_str() {
        "" | "tcp" | "raw" => "TCP".into(),
        "ws" => "WS".into(),
        "grpc" => "gRPC".into(),
        "http" | "h2" => "HTTP".into(),
        "httpupgrade" => "HTTPUp.".into(),
        "xhttp" => "XHTTP".into(),
        "kcp" => "mKCP".into(),
        "quic" => "QUIC".into(),
        "udp" => "UDP".into(),
        other => other.to_ascii_uppercase(),
    }
}

fn connection_row(state: &State, p: &bifrost_core::Profile, k: &Kit) -> El {
    let view = &state.snapshot.settings.view;
    let horizontal = view.orientation == ListOrientation::Horizontal;
    let row_h = view.row_height.points();
    let compact = matches!(view.row_height, RowHeight::Compact);
    let id = p.id.clone();
    let selected = state.snapshot.selected_id.as_deref() == Some(p.id.as_str());
    let active = state.is_active(&p.id);
    let checked = state.batch_mode && state.multi_selected.contains(&p.id);
    let ember = theme::brand(k.dark);
    let day = bifrost_core::now_unix() / 86_400;

    let mut title_row = row().w_full().gap(6.0).items_center().child(
        text(p.display_name().to_owned())
            .font(theme::sans(
                if compact {
                    12.5
                } else if horizontal {
                    13.0
                } else {
                    13.5
                },
                550.0,
            ))
            .color(k.c.text_base)
            .min_w(0.0)
            .truncate()
            .help_when_truncated(p.display_name().to_owned())
            .key("row-name"),
    );
    if active {
        title_row = title_row.child(
            widgets::dot(k.c.success.fg, 6.0)
                .key("row-active")
                .help("Active connection"),
        );
    }

    let show_address = view.show_address;
    let show_port = view.show_port;
    let meta_text = if show_address || show_port {
        p.transport_label()
    } else {
        format!("{} · {}", p.endpoint(), p.transport_label())
    };
    let title_block = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(if compact { 0.0 } else { 1.0 })
        .child(if state.batch_mode {
            title_row.key("row-title-selectable")
        } else {
            title_row
        });
    let title_block = if compact {
        title_block
    } else {
        title_block.child(
            text(meta_text)
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_faint)
                .min_w(0.0)
                .truncate()
                .key("row-meta"),
        )
    };

    let auto_width = |text: &str, min: f32, max: f32| -> f32 {
        if view.auto_fit_columns {
            ((text.chars().count() as f32) * 6.2 + 14.0).clamp(min, max)
        } else {
            min
        }
    };
    let mut cells: Vec<El> = Vec::new();
    let push = |el: El, cells: &mut Vec<El>| {
        cells.push(el);
    };

    if view.show_protocol {
        let text_tag = theme::protocol_tag(p.protocol);
        let w = auto_width(text_tag, 46.0, 70.0);
        push(
            text(text_tag.to_owned())
                .font(theme::mono(9.5, 550.0))
                .color(if selected {
                    k.c.text_muted
                } else {
                    k.c.text_faint
                })
                .w(w)
                .min_w(0.0)
                .truncate()
                .key("col-protocol"),
            &mut cells,
        );
    }
    if view.show_remarks {
        push(title_block, &mut cells);
    } else {
        // Keep title accessible when remarks column is hidden by rendering a compact label.
        push(
            row().grow(1.0).min_w(0.0).child(
                text(p.display_name().to_owned())
                    .font(theme::sans(12.0, 500.0))
                    .color(k.c.text_muted)
                    .truncate(),
            ),
            &mut cells,
        );
    }
    if view.show_address {
        let addr = p.address.clone();
        let w = auto_width(&addr, if state.batch_mode { 142.0 } else { 162.0 }, 250.0);
        push(
            text(addr.clone())
                .font(theme::mono(11.0, 450.0))
                .color(k.c.text_muted)
                .w(w)
                .min_w(0.0)
                .truncate()
                .help_when_truncated(addr)
                .key("col-address"),
            &mut cells,
        );
    }
    if view.show_port {
        let port = p.port.to_string();
        let w = auto_width(&port, 42.0, 60.0);
        push(
            text(port)
                .font(theme::mono(11.0, 450.0))
                .color(k.c.text_muted)
                .w(w)
                .min_w(0.0)
                .truncate()
                .key("col-port"),
            &mut cells,
        );
    }
    if view.show_network {
        let net = network_short(&p.network);
        let w = auto_width(&net, 48.0, 80.0);
        push(
            text(net)
                .font(theme::mono(10.5, 450.0))
                .color(k.c.text_faint)
                .w(w)
                .min_w(0.0)
                .truncate()
                .key("col-network"),
            &mut cells,
        );
    }
    if view.show_security {
        let sec = p.tls.label().to_string();
        let w = auto_width(&sec, 52.0, 76.0);
        push(
            text(sec)
                .font(theme::mono(10.5, 450.0))
                .color(k.c.text_faint)
                .w(w)
                .min_w(0.0)
                .truncate()
                .key("col-security"),
            &mut cells,
        );
    }
    if view.show_subscription {
        let name = state.sub_name(p.sub_id.as_deref());
        let w = auto_width(&name, 78.0, 130.0);
        push(
            text(name.clone())
                .font(theme::sans(11.0, 440.0))
                .color(k.c.text_faint)
                .w(w)
                .min_w(0.0)
                .truncate()
                .help_when_truncated(name)
                .key("col-subscription"),
            &mut cells,
        );
    }
    if view.show_delay {
        push(latency_chip(state, p, k), &mut cells);
    }
    if view.show_speed {
        use bifrost_core::SpeedState;
        let speed_result = state.snapshot.speeds.get(&p.id);
        let live = if active {
            state
                .snapshot
                .profile_speeds
                .get(&p.id)
                .copied()
                .or_else(|| {
                    let t = &state.snapshot.traffic;
                    (t.up_bps > 0 || t.down_bps > 0).then_some((t.up_bps, t.down_bps))
                })
        } else {
            None
        };
        let cell = match speed_result {
            Some(SpeedState::Testing) => text("Testing…".to_owned())
                .font(theme::mono(10.5, 450.0))
                .color(k.c.text_muted)
                .w(auto_width("Testing…", 88.0, 130.0))
                .min_w(0.0)
                .truncate()
                .key("col-speed"),
            Some(SpeedState::Ok {
                bytes_per_sec,
                bytes,
                elapsed_ms,
            }) => {
                let label = format!("↓{}", theme::fmt_rate(*bytes_per_sec));
                text(label.clone())
                    .font(theme::mono(10.5, 500.0))
                    .color(k.c.text_muted)
                    .w(auto_width(&label, 88.0, 130.0))
                    .min_w(0.0)
                    .truncate()
                    .help(format!(
                        "Speed test: {label} ({} in {} ms)",
                        theme::fmt_bytes(*bytes),
                        elapsed_ms
                    ))
                    .key("col-speed")
            }
            Some(SpeedState::Failed { message }) => {
                let label = if message.contains("timeout") {
                    "Timeout"
                } else {
                    "Failed"
                };
                text(label.to_owned())
                    .font(theme::mono(10.5, 450.0))
                    .color(k.c.danger.fg)
                    .w(auto_width(label, 88.0, 130.0))
                    .min_w(0.0)
                    .truncate()
                    .help(format!("Speed test failed: {message}"))
                    .key("col-speed")
            }
            None => {
                let label = match live {
                    Some((up, down)) => {
                        format!("↓{} ↑{}", theme::fmt_rate(down), theme::fmt_rate(up))
                    }
                    None => "—".into(),
                };
                text(label.clone())
                    .font(theme::mono(10.5, 450.0))
                    .color(if active {
                        k.c.text_muted
                    } else {
                        k.c.text_faint
                    })
                    .w(auto_width(&label, 88.0, 130.0))
                    .min_w(0.0)
                    .truncate()
                    .key("col-speed")
            }
        };
        push(cell, &mut cells);
    }
    if view.ip_visible() {
        let label = state
            .ip_info_for(&p.id)
            .map(|i| i.summary())
            .unwrap_or_else(|| "—".into());
        push(
            text(label.clone())
                .font(theme::sans(10.5, 440.0))
                .color(k.c.text_muted)
                .w(auto_width(&label, 110.0, 190.0))
                .min_w(0.0)
                .truncate()
                .help_when_truncated(label)
                .key("col-ip"),
            &mut cells,
        );
    }
    if view.show_today || view.show_total {
        let stat = state.profile_stats(&p.id);
        if view.show_today {
            let label = match (state.snapshot.settings.stats_enabled, stat) {
                (true, Some(s)) => {
                    let (tu, td) = s.today_on(day);
                    if tu == 0 && td == 0 {
                        "—".into()
                    } else {
                        format!("↓{} ↑{}", theme::fmt_bytes(td), theme::fmt_bytes(tu))
                    }
                }
                _ => "—".into(),
            };
            push(
                text(label.clone())
                    .font(theme::mono(10.0, 450.0))
                    .color(k.c.text_faint)
                    .w(auto_width(&label, 92.0, 140.0))
                    .min_w(0.0)
                    .truncate()
                    .key("col-today"),
                &mut cells,
            );
        }
        if view.show_total {
            let label = match (state.snapshot.settings.stats_enabled, stat) {
                (true, Some(s)) if s.up > 0 || s.down > 0 => {
                    format!("↓{} ↑{}", theme::fmt_bytes(s.down), theme::fmt_bytes(s.up))
                }
                _ => "—".into(),
            };
            push(
                text(label.clone())
                    .font(theme::mono(10.0, 450.0))
                    .color(k.c.text_faint)
                    .w(auto_width(&label, 100.0, 150.0))
                    .min_w(0.0)
                    .truncate()
                    .key("col-total"),
                &mut cells,
            );
        }
    }

    let mut marker = el()
        .w(2.0)
        .h(if compact { 16.0 } else { 20.0 })
        .shrink()
        .radius(1.0)
        .fill(if selected { ember } else { Color::TRANSPARENT });
    if state.batch_mode {
        marker = el()
            .w(2.0)
            .h(if compact { 16.0 } else { 20.0 })
            .shrink()
            .radius(1.0)
            .fill(if selected { ember } else { Color::TRANSPARENT });
    }
    let mut leading: Vec<El> = vec![marker];
    if state.batch_mode {
        leading.push(
            row()
                .w(16.0)
                .h(16.0)
                .shrink()
                .items_center()
                .justify_center()
                .radius(4.0)
                .fill(if checked { ember } else { Color::TRANSPARENT })
                .border(1.0, if checked { ember } else { k.c.border_weak })
                .child(
                    text(if checked { "✓" } else { "" })
                        .font(theme::sans(10.0, 700.0))
                        .color(k.c.bg_base)
                        .key(format!("row-check-{}", p.id)),
                )
                .key(format!("row-checkbox-{}", p.id)),
        );
    }
    if view.drag_sort {
        leading.push(
            text("⋮⋮")
                .font(theme::mono(10.0, 450.0))
                .color(k.c.text_faint)
                .shrink()
                .help("Drag to reorder"),
        );
    }

    let drag_id = id.clone();
    let drop_target = id.clone();
    let press_id = id.clone();
    let double_id = id.clone();
    let drag_enabled = view.drag_sort;

    let base_fill = if selected {
        k.c.layer_01
    } else {
        Color::TRANSPARENT
    };

    let row_el = if horizontal {
        let mut card_cells = row().w_full().flex_wrap().gap(6.0).items_center();
        for c in cells {
            card_cells = card_cells.child(c);
        }
        col()
            .key(format!("row-{}", p.id))
            .role("listitem")
            .label(format!(
                "{} — {} on {}",
                p.display_name(),
                p.protocol.label(),
                p.endpoint()
            ))
            .description(if active { "active" } else { "" })
            .focusable(true)
            .cursor(Cursor::Pointer)
            .w(356.0)
            .shrink()
            .min_h(if compact {
                54.0
            } else if row_h <= 54.0 {
                70.0
            } else {
                78.0
            })
            .px(9.0)
            .py(8.0)
            .gap(4.0)
            .radius(8.0)
            .fill(k.c.layer_01)
            .border(
                1.0,
                if selected {
                    k.c.border_strong
                } else {
                    k.c.border_weak
                },
            )
            .hover_fill(k.c.hover)
            .children(leading)
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .items_center()
                    .child(
                        text(p.display_name().to_owned())
                            .font(theme::sans(13.0, 560.0))
                            .color(k.c.text_base)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(if active {
                        text("Active")
                            .font(theme::sans(10.5, 500.0))
                            .color(k.c.text_muted)
                    } else {
                        el()
                    }),
            )
            .child(card_cells)
    } else {
        let mut r = row()
            .key(format!("row-{}", p.id))
            .role("listitem")
            .label(format!(
                "{} — {} on {}",
                p.display_name(),
                p.protocol.label(),
                p.endpoint()
            ))
            .description(if active { "active" } else { "" })
            .focusable(true)
            .cursor(Cursor::Pointer)
            .w_full()
            .h(row_h)
            .pl(4.0)
            .pr(10.0)
            .gap(if view.auto_fit_columns { 6.0 } else { 8.0 })
            .items_center()
            .radius(6.0)
            .fill(base_fill)
            .hover_fill(k.c.hover)
            .children(leading);
        for c in cells {
            r = r.child(c);
        }
        r
    };

    let mut row_el = row_el
        .on_press(move |s: &mut State| {
            if !s.rows_clickable() {
                return;
            }
            s.select_profile(Some(press_id.clone()));
            if s.batch_mode {
                s.toggle_multi_selected(&press_id);
            }
        })
        .on_double_press(move |s: &mut State| {
            if s.rows_clickable() && s.snapshot.settings.view.double_click_activate {
                s.row_activate(&double_id);
            }
        });
    if drag_enabled {
        row_el = row_el
            .on_drag_payload(move |s: &State| {
                if s.snapshot.settings.view.drag_sort && s.rows_clickable() {
                    Some(DragPayload::new(ProfileDragPayload(drag_id.clone())))
                } else {
                    None
                }
            })
            .accepts_payload(|s: &State, payload| {
                s.snapshot.settings.view.drag_sort && payload.is::<ProfileDragPayload>()
            })
            .on_payload_drop(move |s: &mut State, payload, _point, _tx| {
                if let Some(drag) = payload.downcast_ref::<ProfileDragPayload>() {
                    s.drop_profile_on(&drag.0, &drop_target);
                }
            });
    }
    row_el
}

fn latency_chip(state: &State, p: &bifrost_core::Profile, k: &Kit) -> El {
    let slot = |child: El| {
        row()
            .w(78.0)
            .shrink()
            .justify_end()
            .items_center()
            .child(child)
    };
    match state.delay_of(&p.id) {
        Some(DelayView::Testing) => slot(
            row()
                .gap(5.0)
                .items_center()
                .child(Spinner::new().size(11.0).color(k.c.text_muted).build(k))
                .child(
                    text("Testing")
                        .font(theme::sans(11.5, 440.0))
                        .color(k.c.text_muted),
                ),
        ),
        Some(DelayView::Ok { ms, real }) => {
            let color = theme::latency_color(ms, k);
            let mut chip = row()
                .gap(5.0)
                .items_center()
                .child(widgets::dot(color, 5.5));
            if real {
                chip = chip.child(widgets::dot(k.c.text_faint, 3.0).help("Real request"));
            }
            slot(
                chip.child(
                    text(format!("{ms} ms"))
                        .font(theme::mono(11.5, 450.0))
                        .color(k.c.text_muted),
                ),
            )
        }
        Some(DelayView::Failed { .. }) => slot(
            text("Timeout")
                .font(theme::sans(11.5, 500.0))
                .color(k.c.danger.fg),
        ),
        None => slot(
            text("—")
                .font(theme::mono(11.5, 450.0))
                .color(k.c.text_faint),
        ),
    }
}
