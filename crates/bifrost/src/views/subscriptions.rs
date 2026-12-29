//! Subscriptions page: one flat, hairline-separated list of remote subscriptions and local groups.

use bifrost_core::{SubKind, Subscription, now_unix};
use rune::{Cursor, El, ScrollSpec, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Spinner};

use crate::icons as ic;
use crate::state::{Page, State};
use crate::theme::{self, Tone};
use crate::views::widgets;

pub fn subscriptions_pane(state: &State, k: &Kit, narrow: bool) -> El {
    let snap = &state.snapshot;
    let subtitle = format!(
        "{} {} · {} {}",
        snap.subscriptions.len(),
        if snap.subscriptions.len() == 1 {
            "group"
        } else {
            "groups"
        },
        snap.profiles.len(),
        if snap.profiles.len() == 1 {
            "connection"
        } else {
            "connections"
        }
    );

    let header = row()
        .w_full()
        .key("page-header")
        .px(if narrow { 20.0 } else { 24.0 })
        .pt(18.0)
        .pb(12.0)
        .gap(10.0)
        .items_center()
        .child(
            col()
                .gap(1.0)
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text("Subscriptions")
                        .font(theme::sans(20.0, 640.0))
                        .color(k.c.text_base)
                        .w_full()
                        .truncate(),
                )
                .child(
                    text(subtitle)
                        .font(theme::sans(12.0, 440.0))
                        .color(k.c.text_muted)
                        .w_full()
                        .truncate(),
                ),
        )
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(
                    Button::new("Update all")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Large)
                        .leading_with(|c| icon(&ic::REFRESH, 12.5).color(c))
                        .help("Update enabled subscriptions (honours selected groups and proxy setting)")
                        .on_press(|s: &mut State| s.refresh_all_subscriptions(None, None))
                        .build(k)
                        .key("btn-update-all-subs"),
                )
                .child(
                    Button::new("Import from v2rayN")
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Large)
                        .leading_with(|c| icon(&ic::DOWNLOAD, 12.5).color(c))
                        .help("Read servers from a local v2rayN database")
                        .on_press(|s: &mut State| s.import_v2rayn())
                        .build(k)
                        .key("btn-import-v2rayn"),
                )
                .child(
                    Button::new("Add subscription")
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Large)
                        .leading_with(|c| icon(&ic::PLUS, 12.5).color(c))
                        .on_press(|s: &mut State| s.open_add_sub())
                        .build(k)
                        .key("btn-add-sub"),
                ),
        );

    let mut list = col()
        .w_full()
        .child(widgets::hairline(k).key("subs-rule-top"));
    for sub in &snap.subscriptions {
        list = list.child(sub_row(state, sub, k));
    }
    list = list.child(add_row(k));

    col()
        .key("subscriptions-page")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(k.c.bg_base)
        .child(header)
        .child(
            col()
                .key("subscriptions-scroll")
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
                        .px(if narrow { 20.0 } else { 24.0 })
                        .pb(20.0)
                        .child(list),
                ),
        )
}

fn sub_row(state: &State, sub: &Subscription, k: &Kit) -> El {
    let now = now_unix();
    let local = sub.kind == SubKind::Local;
    let count = state.count_for_sub(&sub.id);
    let refreshing = state.is_refreshing(&sub.id);

    // ---- Heading + actions -------------------------------------------------
    let kind = if local { "LOCAL" } else { "REMOTE" };
    let source_line = if local {
        "local group".to_owned()
    } else {
        let extra = sub.all_urls().len().saturating_sub(1);
        if extra > 0 {
            format!("{} (+{extra} more)", theme::url_host(&sub.url))
        } else {
            theme::url_host(&sub.url)
        }
    };

    let open_id = sub.id.clone();
    let update_id = sub.id.clone();
    let proxy_update_id = sub.id.clone();
    let edit_id = sub.id.clone();
    let delete_id = sub.id.clone();
    let collapse_id = sub.id.clone();
    let up_id = sub.id.clone();
    let down_id = sub.id.clone();
    let copy_id = sub.id.clone();
    let is_collapsed = sub.collapsed;
    let is_remote = !local;
    let sub_idx = state
        .snapshot
        .subscriptions
        .iter()
        .position(|s| s.id == sub.id)
        .unwrap_or(0);
    let sub_count = state.snapshot.subscriptions.len();

    let mut actions = row()
        .key("sub-actions")
        .gap(2.0)
        .items_center()
        .shrink()
        .child(
            IconButton::new(if is_collapsed {
                &ic::CHEVRON_RIGHT
            } else {
                &ic::CHEVRON_DOWN
            })
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Regular)
            .label(if is_collapsed { "Expand group" } else { "Collapse group" })
            .help(if is_collapsed { "Expand group" } else { "Collapse group" })
            .on_press(move |s: &mut State| s.set_subscription_collapsed(&collapse_id, !is_collapsed))
            .build(k)
            .key(format!("sub-collapse-{}", sub.id)),
        );
    if sub_idx > 0 {
        actions = actions.child(
            IconButton::new(&ic::ARROW_UP)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Regular)
                .label("Move group up")
                .help("Move group up")
                .on_press(move |s: &mut State| {
                    s.reorder_subscription(&up_id, bifrost_core::ReorderAction::Up)
                })
                .build(k)
                .key(format!("sub-up-{}", sub.id)),
        );
    }
    if sub_idx + 1 < sub_count {
        actions = actions.child(
            IconButton::new(&ic::ARROW_DOWN)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Regular)
                .label("Move group down")
                .help("Move group down")
                .on_press(move |s: &mut State| {
                    s.reorder_subscription(&down_id, bifrost_core::ReorderAction::Down)
                })
                .build(k)
                .key(format!("sub-down-{}", sub.id)),
        );
    }
    actions = actions.child(
        IconButton::new(&ic::CHEVRON_RIGHT)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Regular)
            .label("Open connections")
            .help("Open connections")
            .on_press(move |s: &mut State| {
                s.page = Page::Connections;
                s.group = crate::state::GroupFilter::Sub(open_id.clone());
                s.menu = None;
            })
            .build(k)
            .key(format!("sub-open-{}", sub.id)),
    );
    if is_remote {
        if refreshing {
            actions = actions.child(
                IconButton::from_el(Spinner::new().size(13.0).color(k.c.text_muted).build(k))
                    .variant(IconButtonVariant::GhostMuted)
                    .control_size(ControlSize::Regular)
                    .disabled(true)
                    .label("Updating subscription")
                    .help("Updating…")
                    .build(k)
                    .key(format!("sub-update-{}", sub.id)),
            );
        } else {
            actions = actions
                .child(
                    IconButton::new(&ic::REFRESH)
                        .variant(IconButtonVariant::GhostMuted)
                        .control_size(ControlSize::Regular)
                        .label("Update subscription")
                        .help(if sub.enabled {
                            "Update subscription"
                        } else {
                            "Update subscription (paused for automatic updates)"
                        })
                        .on_press(move |s: &mut State| s.refresh_subscription(&update_id))
                        .build(k)
                        .key(format!("sub-update-{}", sub.id)),
                )
                .child(
                    IconButton::new(&ic::GLOBE)
                        .variant(IconButtonVariant::GhostMuted)
                        .control_size(ControlSize::Regular)
                        .label("Update via local proxy")
                        .help("Update via local proxy")
                        .on_press(move |s: &mut State| {
                            s.refresh_subscription_via_proxy(&proxy_update_id)
                        })
                        .build(k)
                        .key(format!("sub-update-proxy-{}", sub.id)),
                );
        }
    }
    let share_id = sub.id.clone();
    actions = actions
        .child(
            IconButton::new(&ic::EDIT)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Regular)
                .label("Edit subscription")
                .help("Edit subscription")
                .on_press(move |s: &mut State| s.open_edit_sub(&edit_id))
                .build(k)
                .key(format!("sub-edit-{}", sub.id)),
        )
        .child(
            IconButton::new(&ic::QR)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Regular)
                .label("Share QR code")
                .help(if is_remote {
                    "Show QR code for the subscription link"
                } else {
                    "Share local group"
                })
                .on_press(move |s: &mut State| s.open_share_subscription(&share_id))
                .build(k)
                .key(format!("sub-share-{}", sub.id)),
        )
        .child(
            IconButton::new(&ic::COPY)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Regular)
                .label("Copy group links")
                .help("Copy group share links")
                .on_press(move |s: &mut State, tx: &mut rune::Tx| {
                    s.copy_group_links(&copy_id, false, tx)
                })
                .build(k)
                .key(format!("sub-copy-{}", sub.id)),
        )
        .child(
            IconButton::new(&ic::TRASH)
                .variant(IconButtonVariant::GhostDanger)
                .control_size(ControlSize::Regular)
                .skin_with({
                    let danger = k.c.danger.fg;
                    move |mut skin| {
                        skin.icon = danger;
                        skin
                    }
                })
                .label("Delete subscription")
                .help("Delete subscription")
                .on_press(move |s: &mut State| s.open_confirm_delete_sub(&delete_id))
                .build(k)
                .key(format!("sub-delete-{}", sub.id)),
        );

    let top = row()
        .key("sub-top")
        .w_full()
        .gap(12.0)
        .items_start()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    row()
                        .gap(7.0)
                        .items_center()
                        .child(
                            text(sub.name.clone())
                                .font(theme::sans(14.0, 550.0))
                                .color(k.c.text_base)
                                .min_w(0.0)
                                .truncate(),
                        )
                        .child(
                            text(kind)
                                .font(theme::mono(9.5, 550.0))
                                .color(k.c.text_faint)
                                .shrink(),
                        )
                        .child(if !local && !sub.enabled {
                            text("OFF")
                                .font(theme::mono(9.5, 550.0))
                                .color(k.c.warning.fg)
                                .shrink()
                        } else {
                            el()
                        }),
                )
                .child(
                    text(source_line)
                        .font(theme::mono(11.5, 450.0))
                        .color(k.c.text_muted)
                        .w_full()
                        .truncate(),
                )
                .child(if sub.memo.trim().is_empty() {
                    el()
                } else {
                    text(sub.memo.clone())
                        .font(theme::sans(11.5, 440.0))
                        .color(k.c.text_faint)
                        .w_full()
                        .truncate()
                }),
        )
        .child(actions);

    // ---- Info line ---------------------------------------------------------
    let updated_line = if local {
        "No updates needed".to_owned()
    } else {
        match sub.updated_at {
            Some(ts) => format!("Updated {}", theme::fmt_relative(ts, now)),
            None => "Never updated".to_owned(),
        }
    };
    let mut info = row()
        .key("sub-info")
        .w_full()
        .gap(7.0)
        .items_center()
        .child(
            text(format!(
                "{count} {}",
                if count == 1 {
                    "connection"
                } else {
                    "connections"
                }
            ))
            .font(theme::sans(12.0, 450.0))
            .color(k.c.text_muted),
        )
        .child(widgets::dot(k.c.text_faint, 2.5))
        .child(
            text(updated_line)
                .font(theme::sans(12.0, 440.0))
                .color(k.c.text_faint),
        )
        .child(el().grow(1.0).min_w(4.0));

    let mut bar_color = k.c.text_base;
    if !local {
        match &sub.usage {
            Some(usage) if usage.total > 0 => {
                let percent = usage.percent();
                bar_color = if percent >= 95.0 {
                    k.c.danger.fg
                } else if percent >= 80.0 {
                    k.c.warning.fg
                } else {
                    k.c.text_base
                };
                info = info
                    .child(
                        text(format!(
                            "{} / {}",
                            theme::fmt_quota(usage.used(), usage.total),
                            theme::fmt_quota(usage.total, usage.total)
                        ))
                        .font(theme::mono(11.0, 450.0))
                        .color(k.c.text_muted),
                    )
                    .child(
                        text(format!("{percent:.0}%"))
                            .font(theme::mono(11.0, 550.0))
                            .color(if percent >= 80.0 {
                                bar_color
                            } else {
                                k.c.text_muted
                            }),
                    );
                if let Some(expire) = usage.expire {
                    info = info
                        .child(widgets::dot(k.c.text_faint, 2.5))
                        .child(expiry_text(expire, now, k));
                }
            }
            Some(usage) => {
                let line = if usage.used() > 0 {
                    format!("Unlimited · {} used", theme::fmt_bytes(usage.used()))
                } else {
                    "Unlimited traffic".to_owned()
                };
                info = info.child(
                    text(line)
                        .font(theme::sans(12.0, 440.0))
                        .color(k.c.text_muted),
                );
                if let Some(expire) = usage.expire {
                    info = info
                        .child(widgets::dot(k.c.text_faint, 2.5))
                        .child(expiry_text(expire, now, k));
                }
            }
            None => {
                info = info.child(
                    text("No usage data")
                        .font(theme::sans(12.0, 440.0))
                        .color(k.c.text_faint),
                );
            }
        }
    }

    // ---- Assemble ----------------------------------------------------------
    let mut card = col()
        .key(format!("sub-card-{}", sub.id))
        .w_full()
        .gap(8.0)
        .pt(14.0)
        .pb(14.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
        .child(top)
        .child(info);

    if !local
        && let Some(usage) = &sub.usage
        && usage.total > 0
    {
        let frac = (usage.percent() / 100.0).clamp(0.0, 1.0) as f32;
        card = card.child(
            el().key("sub-bar")
                .w_full()
                .h(2.0)
                .radius(1.0)
                .fill(k.c.border_weak)
                .child(el().h(2.0).radius(1.0).fill(bar_color).w_frac(frac)),
        );
    }

    if let Some(err) = &sub.last_error {
        card = card.child(
            row()
                .key("sub-error")
                .w_full()
                .gap(6.0)
                .items_start()
                .pt(1.0)
                .child(el().pt(6.0).child(widgets::dot(k.c.danger.fg, 5.0)))
                .child(
                    text(err.clone())
                        .font(theme::sans(11.5, 440.0))
                        .color(k.c.danger.fg)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap()
                        .max_lines(3),
                ),
        );
    }

    card
}

fn expiry_text(expire: i64, now: i64, k: &Kit) -> El {
    let (label, tone) = theme::fmt_expiry(expire, now);
    let color = match tone {
        Tone::Normal => k.c.text_faint,
        Tone::Soon => k.c.warning.fg,
        Tone::Danger => k.c.danger.fg,
    };
    text(label).font(theme::sans(12.0, 440.0)).color(color)
}

fn add_row(k: &Kit) -> El {
    row()
        .key("sub-add-card")
        .role("button")
        .label("Add subscription")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .h(42.0)
        .px(4.0)
        .gap(6.0)
        .items_center()
        .radius(6.0)
        .hover_fill(k.c.hover)
        .on_press(|s: &mut State| s.open_add_sub())
        .child(icon(&ic::PLUS, 12.5).color(k.c.icon_muted))
        .child(
            text("Add subscription")
                .font(theme::sans(12.5, 440.0))
                .color(k.c.text_muted),
        )
}
