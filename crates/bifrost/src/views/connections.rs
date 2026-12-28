//! Connections page: header, flat status strip, quiet search and the connection list.
//!
//! Monochrome by design: type and hairline surfaces carry the hierarchy; colour appears only as
//! tiny latency/status dots, plain semantic text and the thin ember selection marker.

use bifrost_core::{CoreKind, EngineStatus};
use rune::{Color, Cursor, El, ScrollSpec, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Menu, MenuItem,
    Placement, Spinner, TextInput,
};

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
        .separator()
        .item(
            MenuItem::new("Clear results")
                .key("action-clear-delays")
                .icon(&ic::CLOSE)
                .on_select(|s: &mut State| s.clear_delays()),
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
            MenuItem::new("Import links…")
                .key("action-import-links")
                .icon(&ic::LINK)
                .description("Paste share links, one per line")
                .on_select(|s: &mut State| s.open_import_links()),
        )
        .separator()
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
        .open(add_open)
        .on_close(|s: &mut State| s.menu = None)
        .build(k, layer);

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
    let has_selected = state.selected_profile().is_some();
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
    r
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
    if !has_rows && !query.is_empty() {
        return center_state(no_matches(&query, k), k);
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
                ..
            } => {
                let mut h = row().w_full().h(32.0).gap(7.0).items_center();
                if !first_header {
                    h = h.pt(6.0);
                }
                first_header = false;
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

    col()
        .key("connection-list")
        .role("list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_edge_fade(12.0)
        .child(
            col()
                .w_full()
                .px(pad - 4.0)
                .pb(20.0)
                .gap(1.0)
                .children(children),
        )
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

fn connection_row(state: &State, p: &bifrost_core::Profile, k: &Kit) -> El {
    let id = p.id.clone();
    let selected = state.snapshot.selected_id.as_deref() == Some(p.id.as_str());
    let active = state.is_active(&p.id);
    let ember = theme::brand(k.dark);

    let mut title_row = row().gap(7.0).items_center().child(
        text(p.display_name().to_owned())
            .font(theme::sans(13.5, 550.0))
            .color(k.c.text_base)
            .min_w(0.0)
            .truncate()
            .key("row-name"),
    );
    if active {
        title_row = title_row.child(
            row()
                .key("row-active")
                .gap(4.0)
                .items_center()
                .shrink()
                .child(widgets::dot(k.c.success.fg, 5.0))
                .child(
                    text("Active")
                        .font(theme::sans(11.0, 500.0))
                        .color(k.c.text_muted),
                ),
        );
    }

    let meta_row = row()
        .gap(6.0)
        .items_center()
        .child(
            text(p.endpoint())
                .font(theme::mono(11.5, 450.0))
                .color(k.c.text_muted)
                .shrink(),
        )
        .child(
            text(p.transport_label())
                .font(theme::sans(11.5, 440.0))
                .color(k.c.text_faint)
                .min_w(0.0)
                .truncate(),
        );

    row()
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
        .h(54.0)
        .pl(4.0)
        .pr(10.0)
        .gap(8.0)
        .items_center()
        .radius(6.0)
        .fill(if selected {
            k.c.layer_01
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(k.c.hover)
        .on_press({
            let id = id.clone();
            move |s: &mut State| {
                if s.rows_clickable() {
                    s.select_profile(Some(id.clone()));
                }
            }
        })
        .on_double_press({
            let id = id.clone();
            move |s: &mut State| {
                if s.rows_clickable() {
                    s.row_activate(&id);
                }
            }
        })
        .child(el().w(2.0).h(20.0).shrink().radius(1.0).fill(if selected {
            ember
        } else {
            Color::TRANSPARENT
        }))
        .child(
            text(theme::protocol_tag(p.protocol))
                .font(theme::mono(9.5, 550.0))
                .color(if selected {
                    k.c.text_muted
                } else {
                    k.c.text_faint
                })
                .w(46.0)
                .shrink(),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(title_row)
                .child(meta_row),
        )
        .child(latency_chip(state, p, k))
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
