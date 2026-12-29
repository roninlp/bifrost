//! Left sidebar: ember brand mark, page links, subscription groups and a quiet connection summary.

use bifrost_core::{EngineStatus, RuleType};
use rune::{Color, Cursor, El, ScrollSpec, col, icon, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit, Spinner};

use crate::i18n::t;
use crate::icons as ic;
use crate::state::{Dialog, GroupFilter, Page, State};
use crate::theme;
use crate::views::widgets;

pub fn sidebar(state: &State, k: &Kit, narrow: bool) -> El {
    let dark = k.dark;
    let width = if narrow { 190.0 } else { 236.0 };
    let mut nav = col()
        .key("sidebar")
        .w(width)
        .h_full()
        .shrink()
        .fill(k.c.page);

    // ---- Brand -----------------------------------------------------------
    nav = nav.child(
        row()
            .w_full()
            .key("brand")
            .px(16.0)
            .pt(16.0)
            .pb(14.0)
            .gap(9.0)
            .items_center()
            .child(widgets::brand_mark(20.0, k))
            .child(
                col()
                    .gap(0.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .child(
                        text("Bifrost")
                            .font(theme::sans(15.0, 620.0))
                            .color(k.c.text_base)
                            .truncate(),
                    )
                    .child(
                        text(t("app.tagline"))
                            .font(theme::mono(10.0, 450.0))
                            .color(k.c.text_faint)
                            .truncate(),
                    ),
            ),
    );

    // ---- Pages -----------------------------------------------------------
    let on_connections_all = state.page == Page::Connections && state.group == GroupFilter::All;
    let on_subscriptions = state.page == Page::Subscriptions;
    nav = nav.child(
        col()
            .w_full()
            .px(10.0)
            .gap(2.0)
            .child(
                nav_row(
                    "nav-connections",
                    &ic::SERVER,
                    t("nav.connections"),
                    state.snapshot.profiles.len().to_string(),
                    on_connections_all,
                    k,
                )
                .on_press(|s: &mut State| {
                    s.page = Page::Connections;
                    s.group = GroupFilter::All;
                    s.menu = None;
                }),
            )
            .child(
                nav_row(
                    "nav-subscriptions",
                    &ic::SUBSCRIPTIONS,
                    t("nav.subscriptions"),
                    state.snapshot.subscriptions.len().to_string(),
                    on_subscriptions,
                    k,
                )
                .on_press(|s: &mut State| {
                    s.page = Page::Subscriptions;
                    s.menu = None;
                }),
            )
            .child(
                nav_row(
                    "nav-routing",
                    &ic::ROUTE,
                    t("nav.routing"),
                    state.snapshot.settings.routing.rules.len().to_string(),
                    state.dialog == Dialog::Routing,
                    k,
                )
                .on_press(|s: &mut State| s.open_routing()),
            )
            .child(
                nav_row(
                    "nav-dns",
                    &ic::GLOBE,
                    t("nav.dns"),
                    state
                        .snapshot
                        .settings
                        .routing
                        .rules
                        .iter()
                        .filter(|r| matches!(r.rule_type, RuleType::Dns | RuleType::All))
                        .count()
                        .to_string(),
                    state.dialog == Dialog::Dns,
                    k,
                )
                .on_press(|s: &mut State| s.open_dns()),
            )
            .child(
                nav_row(
                    "nav-integration",
                    &ic::POWER,
                    t("nav.integration"),
                    if state.snapshot.settings.tun.enabled {
                        "TUN".to_string()
                    } else {
                        String::new()
                    },
                    state.dialog == Dialog::Integration,
                    k,
                )
                .on_press(|s: &mut State| s.open_integration()),
            )
            .child(
                nav_row(
                    "nav-clash",
                    &ic::GAUGE,
                    t("nav.clash"),
                    state.snapshot.clash_connections.len().to_string(),
                    state.dialog == Dialog::Clash,
                    k,
                )
                .on_press(|s: &mut State| s.open_clash()),
            )
            .child(
                nav_row(
                    "nav-logs",
                    &ic::CLOCK,
                    t("nav.logs"),
                    if state.snapshot.logs.is_empty() {
                        String::new()
                    } else {
                        state.snapshot.logs.len().to_string()
                    },
                    state.dialog == Dialog::Logs,
                    k,
                )
                .on_press(|s: &mut State| s.open_logs()),
            ),
    );

    // ---- Groups ----------------------------------------------------------
    nav = nav.child(
        row().w_full().px(10.0).pt(16.0).pb(4.0).child(
            row()
                .w_full()
                .pl(10.0)
                .pr(4.0)
                .items_center()
                .child(
                    text(t("nav.groups"))
                        .font(theme::caps(10.0))
                        .color(k.c.text_faint)
                        .grow(1.0),
                )
                .child(
                    IconButton::new(&ic::PLUS)
                        .variant(IconButtonVariant::GhostMuted)
                        .control_size(ControlSize::Mini)
                        .label("Add subscription")
                        .help("Add subscription")
                        .on_press(|s: &mut State| s.open_add_sub())
                        .build(k)
                        .key("group-add"),
                ),
        ),
    );

    let mut rows = col().w_full().gap(2.0);
    for sub in &state.snapshot.subscriptions {
        let selected =
            state.page == Page::Connections && state.group == GroupFilter::Sub(sub.id.clone());
        let count = state.count_for_sub(&sub.id);
        let refreshing = state.is_refreshing(&sub.id);
        let id = sub.id.clone();
        let mut r = row()
            .key(format!("group-{}", sub.id))
            .role("button")
            .label(format!("{}, {} connections", sub.name, count))
            .focusable(true)
            .cursor(Cursor::Pointer)
            .w_full()
            .h(30.0)
            .px(8.0)
            .gap(6.0)
            .items_center()
            .radius(6.0)
            .fill(if selected {
                k.c.layer_02
            } else {
                Color::TRANSPARENT
            })
            .hover_fill(if selected {
                Color::TRANSPARENT
            } else {
                k.c.hover
            })
            .on_press(move |s: &mut State| {
                s.page = Page::Connections;
                s.group = GroupFilter::Sub(id.clone());
                s.menu = None;
            })
            .child(
                text(sub.name.clone())
                    .font(theme::sans(12.5, if selected { 520.0 } else { 440.0 }))
                    .color(if selected {
                        k.c.text_base
                    } else {
                        k.c.text_muted
                    })
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            );
        if refreshing {
            r = r.child(Spinner::new().size(10.5).color(k.c.text_muted).build(k));
        } else if sub.last_error.is_some() {
            r = r.child(widgets::dot(k.c.warning.fg, 5.0).help("Last update failed"));
        }
        r = r.child(
            text(count.to_string())
                .font(theme::mono(10.5, 450.0))
                .color(k.c.text_faint),
        );
        rows = rows.child(r);
    }

    nav = nav.child(
        col()
            .key("groups-list")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(col().w_full().px(10.0).pb(8.0).child(rows)),
    );

    // ---- Footer: status summary + settings --------------------------------
    nav = nav.child(widgets::hairline(k));
    nav = nav.child(
        col()
            .w_full()
            .px(16.0)
            .pt(12.0)
            .pb(12.0)
            .gap(10.0)
            .child(status_block(state, k))
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(if narrow {
                        IconButton::new(&ic::SETTINGS)
                            .variant(IconButtonVariant::GhostMuted)
                            .control_size(ControlSize::Regular)
                            .label(t("nav.settings"))
                            .help(t("nav.settings"))
                            .on_press(|s: &mut State| s.open_settings())
                            .build(k)
                            .key("open-settings")
                    } else {
                        row()
                            .key("open-settings")
                            .role("button")
                            .label(t("nav.settings"))
                            .focusable(true)
                            .cursor(Cursor::Pointer)
                            .grow(1.0)
                            .min_w(0.0)
                            .h(28.0)
                            .px(6.0)
                            .gap(8.0)
                            .center_y()
                            .radius(6.0)
                            .hover_fill(k.c.hover)
                            .on_press(|s: &mut State| s.open_settings())
                            .child(icon(&ic::SETTINGS, 14.0).color(k.c.icon_muted))
                            .child(
                                text(t("nav.settings"))
                                    .font(theme::sans(12.5, 440.0))
                                    .color(k.c.text_muted),
                            )
                    })
                    .child(
                        IconButton::new(&ic::DATABASE)
                            .variant(IconButtonVariant::GhostMuted)
                            .control_size(ControlSize::Regular)
                            .label("Backup & restore")
                            .help("Backup & restore (local file or WebDAV)")
                            .on_press(|s: &mut State| s.open_backup_dialog())
                            .build(k)
                            .key("backup-open"),
                    )
                    .child(
                        IconButton::new(&ic::KEYBOARD)
                            .variant(IconButtonVariant::GhostMuted)
                            .control_size(ControlSize::Regular)
                            .label(t("nav.shortcuts"))
                            .help(t("settings.open_shortcuts"))
                            .on_press(|s: &mut State| s.open_shortcuts())
                            .build(k)
                            .key("shortcuts-open"),
                    )
                    .child(
                        IconButton::new(&ic::REFRESH)
                            .variant(IconButtonVariant::GhostMuted)
                            .control_size(ControlSize::Regular)
                            .label(t("nav.updates"))
                            .help(t("settings.open_updates"))
                            .on_press(|s: &mut State| s.open_updates())
                            .build(k)
                            .key("updates-open"),
                    )
                    .child(
                        IconButton::new(if dark { &ic::SUN } else { &ic::MOON })
                            .variant(IconButtonVariant::GhostMuted)
                            .control_size(ControlSize::Regular)
                            .label(if dark {
                                "Switch to light theme"
                            } else {
                                "Switch to dark theme"
                            })
                            .help(if dark {
                                "Switch to light theme"
                            } else {
                                "Switch to dark theme"
                            })
                            .on_press(move |s: &mut State| {
                                s.ui_dark = Some(!dark);
                            })
                            .build(k)
                            .key("theme-toggle"),
                    ),
            ),
    );

    nav
}

fn nav_row(
    key: &'static str,
    glyph: &'static rune::Icon,
    label: &'static str,
    count: String,
    selected: bool,
    k: &Kit,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(format!("{label}, {count}"))
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .h(30.0)
        .px(8.0)
        .gap(8.0)
        .items_center()
        .radius(6.0)
        .fill(if selected {
            k.c.layer_02
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(if selected {
            Color::TRANSPARENT
        } else {
            k.c.hover
        })
        .child(icon(glyph, 15.0).color(if selected {
            k.c.icon_base
        } else {
            k.c.icon_muted
        }))
        .child(
            text(label)
                .font(theme::sans(12.5, if selected { 520.0 } else { 440.0 }))
                .color(if selected {
                    k.c.text_base
                } else {
                    k.c.text_muted
                })
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            text(count)
                .font(theme::mono(10.5, 450.0))
                .color(k.c.text_faint),
        )
}

fn status_block(state: &State, k: &Kit) -> El {
    let snap = &state.snapshot;
    let (dot, label, node, node_color) = match &snap.engine {
        EngineStatus::Running { .. } => {
            let node = state
                .active_profile()
                .map(|p| p.display_name().to_owned())
                .unwrap_or_else(|| "No server selected".to_owned());
            (k.c.success.fg, "Connected", node, k.c.text_muted)
        }
        EngineStatus::Starting { profile, .. } => {
            let node = profile
                .as_deref()
                .and_then(|id| snap.profile(id))
                .map(|p| p.display_name().to_owned())
                .unwrap_or_else(|| "Starting proxy core".to_owned());
            (theme::brand(k.dark), "Connecting…", node, k.c.text_muted)
        }
        EngineStatus::Failed { .. } => (
            k.c.danger.fg,
            "Connection failed",
            "Retry from the header".to_owned(),
            k.c.text_faint,
        ),
        EngineStatus::Stopped => match state.selected_profile() {
            Some(p) => (
                k.c.text_faint,
                "Disconnected",
                format!("Selected · {}", p.display_name()),
                k.c.text_muted,
            ),
            None => (
                k.c.text_faint,
                "Disconnected",
                "No server selected".to_owned(),
                k.c.text_faint,
            ),
        },
    };

    let mut block = col()
        .key("sidebar-status")
        .w_full()
        .gap(3.0)
        .child(
            row()
                .key("sb-state-row")
                .w_full()
                .gap(6.0)
                .items_center()
                .child(widgets::dot(dot, 6.0))
                .child(
                    text(label)
                        .font(theme::sans(12.0, 550.0))
                        .color(k.c.text_base)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                ),
        )
        .child(
            text(node)
                .font(theme::sans(11.5, 440.0))
                .color(node_color)
                .w_full()
                .truncate()
                .key("sb-node"),
        );
    if matches!(snap.engine, EngineStatus::Running { .. }) {
        let t = &snap.traffic;
        block = block.child(
            row()
                .key("sb-speeds")
                .w_full()
                .gap(8.0)
                .items_center()
                .pt(1.0)
                .child(
                    text(format!("↓ {}", theme::fmt_rate(t.down_bps)))
                        .font(theme::mono(11.0, 450.0))
                        .color(k.c.text_muted),
                )
                .child(
                    text(format!("↑ {}", theme::fmt_rate(t.up_bps)))
                        .font(theme::mono(11.0, 450.0))
                        .color(k.c.text_faint),
                ),
        );
    }
    block
}
