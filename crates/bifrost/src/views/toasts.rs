//! Bottom-right toast stack: small neutral surfaces with a semantic dot and a close button.

use bifrost_core::NoticeKind;
use rune::{El, Shadow, TextStyle, col, el, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit};

use crate::icons as ic;
use crate::state::{State, ToastItem};
use crate::theme;
use crate::views::widgets;

pub fn toasts_overlay(state: &State, k: &Kit) -> Option<El> {
    let items = state.visible_toasts();
    if items.is_empty() {
        return None;
    }
    let mut region = col()
        .key("toast-region")
        .role("region")
        .label("Notifications")
        .pin(None, None, Some(20.0), Some(20.0))
        .gap(8.0)
        .items_end();
    for item in items {
        region = region.child(toast_card(&item, k));
    }
    Some(region)
}

fn toast_card(item: &ToastItem, k: &Kit) -> El {
    let color = theme::notice_color(item.kind, k);
    let id = item.id;
    row()
        .key(format!("toast-{}", item.id))
        .role(
            if matches!(item.kind, NoticeKind::Error | NoticeKind::Warning) {
                "alert"
            } else {
                "status"
            },
        )
        .label(item.text.clone())
        .w(352.0)
        .pl(12.0)
        .pr(4.0)
        .py(9.0)
        .gap(8.0)
        .items_start()
        .radius(8.0)
        .fill(k.c.layer_02)
        .border(1.0, k.c.border_weak)
        .box_shadow(Shadow {
            x: 0.0,
            y: 6.0,
            blur: 20.0,
            spread: 0.0,
            color: rune::Color::BLACK.alpha(if k.dark { 0.35 } else { 0.10 }),
            inset: false,
        })
        .child(
            el().h(18.0)
                .shrink()
                .items_center()
                .child(widgets::dot(color, 6.0)),
        )
        .child(
            el().grow(1.0).min_w(0.0).child(
                text(item.text.clone())
                    .font(TextStyle::new(12.5, 450.0).lh(18.0))
                    .color(k.c.text_base)
                    .w_full()
                    .wrap()
                    .max_lines(3),
            ),
        )
        .child(
            IconButton::new(&ic::CLOSE)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Mini)
                .label("Dismiss notification")
                .help("Dismiss")
                .on_press(move |s: &mut State| s.dismiss_toast(id))
                .build(k)
                .key(format!("toast-close-{}", item.id)),
        )
}
