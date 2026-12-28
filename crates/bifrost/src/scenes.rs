//! Deterministic demo scenes for `--scene <name>` headless renders and scripted checks.
//!
//! Every scene builds its state from `demo` data only and never touches the live backend,
//! config directory, network or core binaries.

use std::collections::HashMap;

use bifrost_core::{Busy, DelayState, EngineStatus, NoticeKind, Settings, Snapshot, Traffic};
use rune::TextEdit;

use crate::demo;
use crate::state::{GroupFilter, Page, State};

/// A named scene: `(name, function that loads the demo state)`.
pub type Scene = (&'static str, fn(&mut State));

pub const SCENES: &[Scene] = &[
    ("demo", scene_demo),
    ("demo-empty", scene_empty),
    ("demo-subs", scene_subs),
    ("demo-dialog-sub", scene_dialog_sub),
    ("demo-dialog-import", scene_dialog_import),
    ("demo-settings", scene_settings),
    ("demo-rename", scene_rename),
    ("demo-confirm-delete", scene_confirm_delete),
    ("demo-disconnected", scene_disconnected),
    ("demo-testing", scene_testing),
    ("demo-error", scene_error),
    ("demo-failed", scene_failed),
    ("demo-toasts", scene_toasts),
];

/// 1. `demo` — Connections / All, connected with an active + selected node, 18 connections.
fn scene_demo(s: &mut State) {
    s.demo = true;
    s.load_demo_data(true);
}

/// 2. `demo-empty` — no subscriptions or connections, disconnected.
fn scene_empty(s: &mut State) {
    s.demo = true;
    s.snapshot = Snapshot {
        subscriptions: Vec::new(),
        profiles: Vec::new(),
        settings: Settings::default(),
        active_id: None,
        selected_id: None,
        engine: EngineStatus::Stopped,
        traffic: Traffic::default(),
        delays: HashMap::new(),
        busy: Busy::default(),
        notices: Vec::new(),
        logs: Vec::new(),
        cores: demo::demo_cores(),
        revision: 1,
    };
    s.reset_ui();
}

/// 3. `demo-subs` — the Subscriptions page with usage bars and the failing subscription.
fn scene_subs(s: &mut State) {
    scene_demo(s);
    s.page = Page::Subscriptions;
}

/// 4. `demo-dialog-sub` — Add subscription dialog with plausible input typed in.
fn scene_dialog_sub(s: &mut State) {
    scene_demo(s);
    s.open_add_sub();
    s.sub_name = TextEdit::new("Studio Network");
    s.sub_url =
        TextEdit::new("https://subs.studio-network.example/api/v1/subscribe?token=demo-4f8a2c");
    s.sub_url.focused = false;
    s.sub_name.focused = false;
}

/// 5. `demo-dialog-import` — Import links dialog with three sample lines and group "Manual".
fn scene_dialog_import(s: &mut State) {
    scene_demo(s);
    s.open_import_links();
    s.import_text = TextEdit::new(IMPORT_SAMPLE);
    s.import_group = TextEdit::new("Manual");
}

pub const IMPORT_SAMPLE: &str = "vless://00000000-0000-4000-8000-00000000f001@203.0.113.51:443?encryption=none&flow=xtls-rprx-vision&security=reality&sni=www.example.net&fp=chrome&pbk=AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA&sid=6a1f0c2d&type=tcp#Osaka%20%C2%B7%20Edge%2001\ntrojan://demo-password@198.51.100.77:443?security=tls&sni=de.example.org#Frankfurt%20%C2%B7%20Edge%2002\nss://YWVzLTI1Ni1nY206ZGVtby1wYXNz@192.0.2.55:8388#Zurich%20%C2%B7%20Edge%2003";

/// 6. `demo-settings` — Settings dialog open.
fn scene_settings(s: &mut State) {
    scene_demo(s);
    s.open_settings();
}

/// 7. `demo-rename` — Rename dialog for the first group.
fn scene_rename(s: &mut State) {
    scene_demo(s);
    if let Some(sub) = s.snapshot.subscriptions.first() {
        let id = sub.id.clone();
        s.open_rename(&id);
    }
}

/// 8. `demo-confirm-delete` — Confirm removing the first subscription and its connections.
fn scene_confirm_delete(s: &mut State) {
    scene_demo(s);
    if let Some(sub) = s.snapshot.subscriptions.first() {
        let id = sub.id.clone();
        s.open_confirm_delete_sub(&id);
    }
}

/// 9. `demo-disconnected` — All connections, disconnected, one row selected in the inspector.
fn scene_disconnected(s: &mut State) {
    s.demo = true;
    s.load_demo_data(false);
}

/// 10. `demo-testing` — several rows mid-test, real delay test running.
fn scene_testing(s: &mut State) {
    scene_demo(s);
    let busy_ids: Vec<String> = s
        .snapshot
        .profiles
        .iter()
        .enumerate()
        .filter(|(i, _)| matches!(*i, 1 | 4 | 6 | 10 | 13))
        .map(|(_, p)| p.id.clone())
        .collect();
    for id in &busy_ids {
        s.snapshot.delays.insert(id.clone(), DelayState::Testing);
    }
    s.snapshot.busy.real_testing = true;
    if let Some(id) = busy_ids.first() {
        s.snapshot.selected_id = Some(id.clone());
    } else {
        s.snapshot.selected_id = None;
    }
}

/// 11. `demo-error` — Seoul Backup selected: last_error set and no connections.
fn scene_error(s: &mut State) {
    s.demo = true;
    s.load_demo_data(false);
    if let Some(sub) = s
        .snapshot
        .subscriptions
        .iter()
        .find(|sub| sub.last_error.is_some())
    {
        let id = sub.id.clone();
        s.group = GroupFilter::Sub(id);
    }
    s.snapshot.selected_id = None;
}

/// 12. `demo-failed` — engine Failed with a port-in-use message and Retry in the status strip.
fn scene_failed(s: &mut State) {
    scene_demo(s);
    s.snapshot.engine = EngineStatus::Failed {
        message: "mixed port 127.0.0.1:20808 is already in use by another process".into(),
    };
    s.snapshot.traffic = Traffic::default();
    s.snapshot.active_id = s.snapshot.profiles.first().map(|p| p.id.clone());
}

/// 13. `demo-toasts` — the three toast kinds stacked in the bottom-right corner.
fn scene_toasts(s: &mut State) {
    scene_demo(s);
    s.push_local_toast(
        NoticeKind::Success,
        "Connected to Tokyo · NTT Edge 01 via sing-box",
    );
    s.push_local_toast(
        NoticeKind::Warning,
        "Pacific Relay is almost out of traffic — 92% of the quota is used",
    );
    s.push_local_toast(
        NoticeKind::Error,
        "Couldn't update “Seoul Backup”: HTTP 403 Forbidden",
    );
}
