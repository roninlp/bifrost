//! Application state and the single dispatch point for UI actions.
//!
//! In live mode every mutation goes through `bifrost_core::Backend` (background work, snapshot
//! polling). In `--scene demo*` mode the same actions mutate a local synthetic snapshot so
//! headless screenshots and scripts exercise the full UI without touching disk or network.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bifrost_core::{
    Backend, Busy, CoreKind, DelayState, EngineStatus, NoticeKind, Profile, Protocol, Settings,
    Snapshot, SubKind, Subscription, ThemePref, Traffic, Wake, fnv1a64, now_unix, parse_links,
    xray_required,
};
use rune::{TextEdit, Tx};

use crate::demo::{self, DemoDelay};
use crate::theme;

/// Local toasts use ids far above any backend notice id so the two spaces never collide.
pub const LOCAL_ID_BASE: u64 = 1 << 62;
/// Seconds a toast stays on screen before auto-dismissing.
pub const TOAST_TTL: f64 = 5.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Connections,
    Subscriptions,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupFilter {
    All,
    Sub(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dialog {
    None,
    AddSub,
    ImportLinks,
    Settings,
    RenameSub(String),
    ConfirmDeleteSub(String),
    ConfirmDeleteProfile(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    Test,
    Add,
}

/// View of a latency entry, decoupled from the core enum so views stay simple.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DelayView<'a> {
    Testing,
    Ok { ms: u32, real: bool },
    Failed { message: &'a str, real: bool },
}

/// One entry in the connection list: either a group header (All view, no search) or a node row.
pub enum ListEntry<'a> {
    Header {
        title: &'a str,
        count: usize,
        sub_id: Option<&'a str>,
        error: bool,
        refreshing: bool,
    },
    Row(&'a Profile),
}

#[derive(Clone, Debug)]
pub struct LocalToast {
    pub id: u64,
    pub kind: NoticeKind,
    pub text: String,
    pub born: f64,
}

#[derive(Clone, Debug)]
pub struct ToastItem {
    pub id: u64,
    pub kind: NoticeKind,
    pub text: String,
}

#[derive(Default)]
pub struct SettingsErrors {
    pub mixed_port: Option<String>,
    pub api_port: Option<String>,
    pub test_url: Option<String>,
    pub timeout: Option<String>,
    pub auto_update: Option<String>,
}

struct DemoStarting {
    core: CoreKind,
}

struct DemoPendingTest {
    ids: Vec<String>,
    done_at: f64,
    real: bool,
}

struct DemoPendingRefresh {
    id: String,
    done_at: f64,
}

pub struct State {
    pub backend: Option<Backend>,
    pub snapshot: Snapshot,
    pub revision: u64,
    pub demo: bool,

    // Navigation
    pub page: Page,
    pub group: GroupFilter,
    pub search: TextEdit,
    pub dialog: Dialog,
    pub menu: Option<MenuKind>,

    // Dialog fields
    pub sub_name: TextEdit,
    pub sub_url: TextEdit,
    pub sub_error: Option<String>,
    pub import_text: TextEdit,
    pub import_group: TextEdit,
    pub import_error: Option<String>,
    pub rename_name: TextEdit,
    pub rename_error: Option<String>,

    // Settings drafts
    pub s_theme: ThemePref,
    pub s_mixed_port: TextEdit,
    pub s_api_port: TextEdit,
    pub s_sing_box: TextEdit,
    pub s_xray: TextEdit,
    pub s_test_url: TextEdit,
    pub s_timeout: TextEdit,
    pub s_user_agent: TextEdit,
    pub s_auto_update: TextEdit,
    pub s_system_proxy: bool,
    pub s_bypass_lan: bool,
    pub s_errors: SettingsErrors,

    /// Sidebar sun/moon override of the resolved theme (instant, not persisted).
    pub ui_dark: Option<bool>,
    /// Last poll clock (seconds since start).
    pub clock: f64,

    // Toasts
    pub dismissed: HashSet<u64>,
    pub notice_seen: HashMap<u64, f64>,
    pub local_toasts: Vec<LocalToast>,
    pub next_local_id: u64,

    /// Connection rows ignore stray presses until this clock time after a dialog closes (the
    /// release that dismisses a dialog must never activate the row underneath it).
    pub row_guard_until: f64,

    // Demo timers
    demo_running_at: Option<f64>,
    demo_starting: Option<DemoStarting>,
    demo_pending_tests: Vec<DemoPendingTest>,
    demo_pending_refresh: Vec<DemoPendingRefresh>,
    demo_test_seq: u64,

    pub v2rayn_hint: Option<PathBuf>,
    pub config_dir: PathBuf,
}

pub fn demo_scene_requested() -> bool {
    let args: Vec<String> = std::env::args().collect();
    let has_scene = args
        .windows(2)
        .any(|w| w[0] == "--scene" && w[1].starts_with("demo"));
    let listing = args
        .iter()
        .any(|a| a == "--list-scenes" || a == "--help" || a == "-h" || a.starts_with("--list-"));
    has_scene || listing
}

impl State {
    pub fn new() -> State {
        let demo = demo_scene_requested();
        let config_dir = bifrost_core::default_config_dir();
        let mut state = State {
            backend: None,
            snapshot: Snapshot::default(),
            revision: 0,
            demo,
            page: Page::Connections,
            group: GroupFilter::All,
            search: TextEdit::new(""),
            dialog: Dialog::None,
            menu: None,
            sub_name: TextEdit::new(""),
            sub_url: TextEdit::new(""),
            sub_error: None,
            import_text: TextEdit::new(""),
            import_group: TextEdit::new("Manual"),
            import_error: None,
            rename_name: TextEdit::new(""),
            rename_error: None,
            s_theme: ThemePref::System,
            s_mixed_port: TextEdit::new(""),
            s_api_port: TextEdit::new(""),
            s_sing_box: TextEdit::new(""),
            s_xray: TextEdit::new(""),
            s_test_url: TextEdit::new(""),
            s_timeout: TextEdit::new(""),
            s_user_agent: TextEdit::new(""),
            s_auto_update: TextEdit::new(""),
            s_system_proxy: false,
            s_bypass_lan: true,
            s_errors: SettingsErrors::default(),
            ui_dark: None,
            clock: 0.0,
            dismissed: HashSet::new(),
            notice_seen: HashMap::new(),
            local_toasts: Vec::new(),
            next_local_id: LOCAL_ID_BASE,
            row_guard_until: 0.0,
            demo_running_at: None,
            demo_starting: None,
            demo_pending_tests: Vec::new(),
            demo_pending_refresh: Vec::new(),
            demo_test_seq: 0,
            v2rayn_hint: None,
            config_dir,
        };
        if state.demo {
            state.load_demo_data(true);
        }
        state
    }

    // ---------------------------------------------------------------------
    // Lifecycle (live backend)
    // ---------------------------------------------------------------------

    pub fn setup(&mut self, wake: rune::Waker) {
        if self.demo || self.backend.is_some() {
            return;
        }
        let waker: Wake = Arc::new(move || wake());
        let backend = Backend::load(self.config_dir.clone(), waker);
        self.snapshot = backend.snapshot();
        self.revision = backend.revision();
        self.v2rayn_hint = Backend::v2rayn_default_path();
        self.backend = Some(backend);
    }

    pub fn shutdown(&self) {
        if let Some(b) = &self.backend {
            b.shutdown();
        }
    }

    /// Called at the start of every frame. Compares the backend revision, advances demo timers
    /// and toasts, and returns `true` only when visible state changed.
    pub fn poll(&mut self, clock: f64) -> bool {
        self.clock = clock;
        let mut changed = false;
        if !self.demo {
            if let Some(b) = &self.backend {
                let rev = b.revision();
                if rev != self.revision {
                    self.revision = rev;
                    self.snapshot = b.snapshot();
                    changed = true;
                }
            }
        } else {
            changed |= self.advance_demo(clock);
        }
        changed |= self.tick_toasts(clock);
        changed
    }

    /// How long until the next poll tick, or `None` when the app is idle and should draw nothing.
    ///
    /// Fast ticks (~180 ms) cover states that change on their own soon: a starting engine, demo
    /// timers, busy flags and local toasts. A running engine (live traffic arrives about once a
    /// second) and backend notices only need a relaxed ~500 ms tick. When stopped or failed with
    /// nothing pending there is no wake at all; the backend waker or user input drives the next
    /// frame.
    pub fn tick_delay(&self) -> Option<Duration> {
        let fast = matches!(self.snapshot.engine, EngineStatus::Starting { .. })
            || self.demo_running_at.is_some()
            || self.any_busy()
            || !self.demo_pending_tests.is_empty()
            || !self.demo_pending_refresh.is_empty()
            || !self.local_toasts.is_empty();
        if fast {
            return Some(Duration::from_millis(180));
        }
        let slow = matches!(self.snapshot.engine, EngineStatus::Running { .. })
            || !self.visible_backend_notices().is_empty();
        if slow {
            return Some(Duration::from_millis(500));
        }
        None
    }

    pub fn any_busy(&self) -> bool {
        let b = &self.snapshot.busy;
        !b.refreshing_subs.is_empty() || b.real_testing || b.tcp_testing || b.importing
    }

    // ---------------------------------------------------------------------
    // Demo data & timers
    // ---------------------------------------------------------------------

    /// Installs the synthetic demo dataset. `connected` starts with a running engine, an active
    /// node and live speeds.
    pub fn load_demo_data(&mut self, connected: bool) {
        let now = now_unix();
        let subs = demo::demo_subscriptions(now);
        let profiles = demo::demo_profiles(&subs, now);
        let first_id = profiles.first().map(|p| p.id.clone());
        let mut delays = HashMap::new();
        for (id, d) in demo::demo_delays(&profiles) {
            delays.insert(
                id,
                match d {
                    DemoDelay::Ok(ms) => DelayState::Ok { ms, real: false },
                    DemoDelay::Failed(m) => DelayState::Failed {
                        message: m.into(),
                        real: false,
                    },
                },
            );
        }
        let traffic = if connected {
            Traffic {
                up_bps: 402_653,
                down_bps: 2_457_600,
                total_up: 214_958_080,
                total_down: 1_286_432_768,
                connections: 14,
            }
        } else {
            Traffic::default()
        };
        let engine = if connected {
            EngineStatus::Running {
                core: CoreKind::SingBox,
                since: now - 2 * demo::HOUR - 5 * 60,
            }
        } else {
            EngineStatus::Stopped
        };
        self.snapshot = Snapshot {
            subscriptions: subs,
            profiles,
            settings: demo::demo_settings(),
            active_id: if connected { first_id.clone() } else { None },
            selected_id: first_id,
            engine,
            traffic,
            delays,
            busy: Busy::default(),
            notices: Vec::new(),
            logs: Vec::new(),
            cores: demo::demo_cores(),
            revision: 1,
        };
        self.reset_ui();
    }

    /// Resets navigation, dialogs, search and toast bookkeeping (not the snapshot).
    pub fn reset_ui(&mut self) {
        self.page = Page::Connections;
        self.group = GroupFilter::All;
        self.search = TextEdit::new("");
        self.dialog = Dialog::None;
        self.row_guard_until = 0.0;
        self.menu = None;
        self.sub_error = None;
        self.import_error = None;
        self.rename_error = None;
        self.dismissed.clear();
        self.notice_seen.clear();
        self.local_toasts.clear();
        self.next_local_id = LOCAL_ID_BASE;
        self.demo_running_at = None;
        self.demo_starting = None;
        self.demo_pending_tests.clear();
        self.demo_pending_refresh.clear();
        self.ui_dark = None;
    }

    fn bump_demo(&mut self) {
        self.snapshot.revision = self.snapshot.revision.wrapping_add(1);
    }

    fn advance_demo(&mut self, clock: f64) -> bool {
        let mut changed = false;
        if let Some(at) = self.demo_running_at
            && clock >= at
        {
            self.demo_running_at = None;
            let core = self
                .demo_starting
                .take()
                .map(|s| s.core)
                .unwrap_or(CoreKind::SingBox);
            self.snapshot.engine = EngineStatus::Running {
                core,
                since: now_unix(),
            };
            changed = true;
        }
        // Latency tests finishing
        let mut i = 0;
        while i < self.demo_pending_tests.len() {
            if clock >= self.demo_pending_tests[i].done_at {
                let pending = self.demo_pending_tests.remove(i);
                for (k, id) in pending.ids.iter().enumerate() {
                    // A newer test may have replaced this entry; still resolve it.
                    let ms = demo_latency(id, pending.real, self.demo_test_seq, k as u64);
                    self.snapshot.delays.insert(
                        id.clone(),
                        DelayState::Ok {
                            ms,
                            real: pending.real,
                        },
                    );
                }
                changed = true;
            } else {
                i += 1;
            }
        }
        if !self.demo_pending_tests.iter().any(|p| !p.real) && self.snapshot.busy.tcp_testing {
            self.snapshot.busy.tcp_testing = false;
            changed = true;
        }
        if !self.demo_pending_tests.iter().any(|p| p.real) && self.snapshot.busy.real_testing {
            self.snapshot.busy.real_testing = false;
            changed = true;
        }
        // Subscription refreshes finishing
        let mut j = 0;
        while j < self.demo_pending_refresh.len() {
            if clock >= self.demo_pending_refresh[j].done_at {
                let pending = self.demo_pending_refresh.remove(j);
                self.finish_demo_refresh(&pending.id);
                changed = true;
            } else {
                j += 1;
            }
        }
        changed
    }

    fn finish_demo_refresh(&mut self, id: &str) {
        self.snapshot.busy.refreshing_subs.remove(id);
        let now = now_unix();
        let Some(idx) = self.snapshot.subscriptions.iter().position(|s| s.id == id) else {
            return;
        };
        let was_error = self.snapshot.subscriptions[idx].last_error.is_some();
        let name = self.snapshot.subscriptions[idx].name.clone();
        self.snapshot.subscriptions[idx].last_error = None;
        self.snapshot.subscriptions[idx].updated_at = Some(now);
        let existing = self
            .snapshot
            .profiles
            .iter()
            .filter(|p| p.sub_id.as_deref() == Some(id))
            .count();
        if was_error && existing == 0 {
            let sub = self.snapshot.subscriptions[idx].clone();
            let profiles = demo::recovered_profiles(&sub, now);
            let n = profiles.len();
            self.snapshot.profiles.extend(profiles);
            self.push_local_toast(
                NoticeKind::Success,
                format!("“{name}” is back online · {n} connections loaded"),
            );
        } else if existing == 0 {
            let sub = self.snapshot.subscriptions[idx].clone();
            let profiles = demo::synthetic_profiles(&sub, now);
            // synthetic_profiles already sets the sub id; dedupe against the current list.
            let mut added = 0usize;
            for p in profiles {
                let duplicate = self
                    .snapshot
                    .profiles
                    .iter()
                    .any(|q| q.id == p.id || q.dedupe_key() == p.dedupe_key());
                if !duplicate {
                    self.snapshot.profiles.push(p);
                    added += 1;
                }
            }
            self.push_local_toast(
                NoticeKind::Success,
                format!("“{name}” updated · {added} connections loaded"),
            );
        } else {
            self.push_local_toast(
                NoticeKind::Success,
                format!("“{name}” updated · {existing} connections"),
            );
        }
    }

    // ---------------------------------------------------------------------
    // Toasts
    // ---------------------------------------------------------------------

    pub fn push_local_toast(&mut self, kind: NoticeKind, text: impl Into<String>) {
        let id = self.next_local_id;
        self.next_local_id = self.next_local_id.wrapping_add(1);
        self.local_toasts.push(LocalToast {
            id,
            kind,
            text: text.into(),
            born: self.clock,
        });
        if self.local_toasts.len() > 6 {
            let extra = self.local_toasts.len() - 6;
            self.local_toasts.drain(0..extra);
        }
    }

    fn visible_backend_notices(&self) -> Vec<&bifrost_core::Notice> {
        self.snapshot
            .notices
            .iter()
            .filter(|n| !self.dismissed.contains(&n.id))
            .collect()
    }

    /// The toasts currently on screen: backend notices followed by local toasts, newest last,
    /// capped at three.
    pub fn visible_toasts(&self) -> Vec<ToastItem> {
        let mut items: Vec<ToastItem> = self
            .visible_backend_notices()
            .into_iter()
            .map(|n| ToastItem {
                id: n.id,
                kind: n.kind,
                text: n.text.clone(),
            })
            .collect();
        for t in &self.local_toasts {
            items.push(ToastItem {
                id: t.id,
                kind: t.kind,
                text: t.text.clone(),
            });
        }
        if items.len() > 3 {
            let extra = items.len() - 3;
            items.drain(0..extra);
        }
        items
    }

    fn tick_toasts(&mut self, clock: f64) -> bool {
        let mut changed = false;
        // Local toasts
        let before = self.local_toasts.len();
        self.local_toasts.retain(|t| clock - t.born < TOAST_TTL);
        if self.local_toasts.len() != before {
            changed = true;
        }
        // Backend notices: first-seen timestamps + auto-dismiss after TTL.
        let ids: Vec<u64> = self
            .snapshot
            .notices
            .iter()
            .map(|n| n.id)
            .filter(|id| !self.dismissed.contains(id))
            .collect();
        for id in &ids {
            match self.notice_seen.get(id).copied() {
                None => {
                    self.notice_seen.insert(*id, clock);
                }
                Some(seen) if clock - seen >= TOAST_TTL => {
                    self.dismissed.insert(*id);
                    changed = true;
                }
                _ => {}
            }
        }
        let live: HashSet<u64> = ids.iter().copied().collect();
        self.notice_seen.retain(|id, _| live.contains(id));
        changed
    }

    pub fn dismiss_toast(&mut self, id: u64) {
        if id >= LOCAL_ID_BASE {
            self.local_toasts.retain(|t| t.id != id);
            return;
        }
        self.dismissed.insert(id);
        if self.demo {
            self.snapshot.notices.retain(|n| n.id != id);
        } else if let Some(b) = &self.backend {
            b.dismiss_notice(id);
        }
    }

    // ---------------------------------------------------------------------
    // Queries
    // ---------------------------------------------------------------------

    pub fn active_profile(&self) -> Option<&Profile> {
        let id = self.snapshot.active_id.as_deref()?;
        self.snapshot.profile(id)
    }

    pub fn selected_profile(&self) -> Option<&Profile> {
        let id = self.snapshot.selected_id.as_deref()?;
        self.snapshot.profile(id)
    }

    pub fn is_active(&self, id: &str) -> bool {
        self.snapshot.active_id.as_deref() == Some(id)
            && matches!(
                self.snapshot.engine,
                EngineStatus::Running { .. } | EngineStatus::Starting { .. }
            )
    }

    pub fn is_refreshing(&self, sub_id: &str) -> bool {
        self.snapshot.busy.refreshing_subs.contains(sub_id)
    }

    pub fn sub_name(&self, sub_id: Option<&str>) -> String {
        match sub_id {
            Some(id) => self
                .snapshot
                .subscriptions
                .iter()
                .find(|s| s.id == id)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| "Ungrouped".to_owned()),
            None => "Ungrouped".to_owned(),
        }
    }

    pub fn count_for_sub(&self, sub_id: &str) -> usize {
        self.snapshot
            .profiles
            .iter()
            .filter(|p| p.sub_id.as_deref() == Some(sub_id))
            .count()
    }

    pub fn delay_of(&self, id: &str) -> Option<DelayView<'_>> {
        self.snapshot.delays.get(id).map(|d| match d {
            DelayState::Testing => DelayView::Testing,
            DelayState::Ok { ms, real } => DelayView::Ok {
                ms: *ms,
                real: *real,
            },
            DelayState::Failed { message, real } => DelayView::Failed {
                message: message.as_str(),
                real: *real,
            },
        })
    }

    pub fn query(&self) -> String {
        self.search.text.trim().to_lowercase()
    }

    fn matches_query(&self, p: &Profile, q: &str) -> bool {
        if q.is_empty() {
            return true;
        }
        let group = self.sub_name(p.sub_id.as_deref());
        let hay = format!(
            "{} {} {} {} {} {}",
            p.remarks,
            p.address,
            p.protocol.label(),
            p.protocol.tag(),
            p.transport_label(),
            group
        )
        .to_lowercase();
        q.split_whitespace().all(|term| hay.contains(term))
    }

    pub fn group_sub_id(&self) -> Option<&str> {
        match &self.group {
            GroupFilter::Sub(id) => Some(id.as_str()),
            GroupFilter::All => None,
        }
    }

    pub fn group_sub(&self) -> Option<&Subscription> {
        let id = self.group_sub_id()?;
        self.snapshot.subscriptions.iter().find(|s| s.id == id)
    }

    /// All profiles in the current group matching the search query, in snapshot order.
    pub fn visible_profiles(&self) -> Vec<&Profile> {
        let q = self.query();
        let group = self.group_sub_id();
        self.snapshot
            .profiles
            .iter()
            .filter(|p| group.is_none_or(|g| p.sub_id.as_deref() == Some(g)))
            .filter(|p| self.matches_query(p, &q))
            .collect()
    }

    /// Whether the search row should be shown for the current view.
    pub fn show_search(&self) -> bool {
        if self.snapshot.profiles.is_empty() {
            return false;
        }
        !self.query().is_empty() || !self.visible_profiles().is_empty()
    }

    /// Entries for the connection list, inserting group headers in the All view when not
    /// searching.
    pub fn list_entries(&self) -> Vec<ListEntry<'_>> {
        let q = self.query();
        let mut out = Vec::new();
        if matches!(self.group, GroupFilter::All) && q.is_empty() {
            let mut placed = vec![false; self.snapshot.profiles.len()];
            for sub in &self.snapshot.subscriptions {
                let mut rows: Vec<&Profile> = Vec::new();
                for (pi, p) in self.snapshot.profiles.iter().enumerate() {
                    if p.sub_id.as_deref() == Some(sub.id.as_str()) {
                        placed[pi] = true;
                        rows.push(p);
                    }
                }
                if !rows.is_empty() {
                    out.push(ListEntry::Header {
                        title: sub.name.as_str(),
                        count: rows.len(),
                        sub_id: Some(sub.id.as_str()),
                        error: false,
                        refreshing: self.is_refreshing(&sub.id),
                    });
                    out.extend(rows.into_iter().map(ListEntry::Row));
                }
            }
            let mut ungrouped: Vec<&Profile> = Vec::new();
            for (pi, p) in self.snapshot.profiles.iter().enumerate() {
                if !placed[pi] {
                    ungrouped.push(p);
                }
            }
            if !ungrouped.is_empty() {
                out.push(ListEntry::Header {
                    title: "Ungrouped",
                    count: ungrouped.len(),
                    sub_id: None,
                    error: false,
                    refreshing: false,
                });
                out.extend(ungrouped.into_iter().map(ListEntry::Row));
            }
        } else {
            out.extend(self.visible_profiles().into_iter().map(ListEntry::Row));
        }
        out
    }

    pub fn group_title(&self) -> String {
        match &self.group {
            GroupFilter::All => "All connections".to_owned(),
            GroupFilter::Sub(id) => self
                .snapshot
                .subscriptions
                .iter()
                .find(|s| &s.id == id)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| "Connections".to_owned()),
        }
    }

    pub fn group_subtitle(&self) -> String {
        let now = now_unix();
        match self.group_sub() {
            None => {
                let n = self.snapshot.profiles.len();
                let groups = self.snapshot.subscriptions.len();
                format!(
                    "{} {} · {} {}",
                    n,
                    if n == 1 { "connection" } else { "connections" },
                    groups,
                    if groups == 1 { "group" } else { "groups" }
                )
            }
            Some(sub) => {
                let n = self.count_for_sub(&sub.id);
                let nodes = format!(
                    "{} {}",
                    n,
                    if n == 1 { "connection" } else { "connections" }
                );
                match sub.kind {
                    SubKind::Local => format!("Local group · {nodes}"),
                    SubKind::Remote => match (&sub.last_error, sub.updated_at) {
                        (Some(_), _) => format!("{nodes} · update failed"),
                        (None, Some(ts)) => {
                            format!("{nodes} · updated {}", theme::fmt_relative(ts, now))
                        }
                        (None, None) => format!("{nodes} · never updated"),
                    },
                }
            }
        }
    }

    // ---------------------------------------------------------------------
    // Selection & connection control
    // ---------------------------------------------------------------------

    pub fn select_profile(&mut self, id: Option<String>) {
        if self.demo {
            self.snapshot.selected_id = id;
            self.bump_demo();
        } else if let Some(b) = &self.backend {
            b.select_profile(id.as_deref());
        }
    }

    pub fn connect(&mut self, id: &str) {
        if self.demo {
            self.demo_connect(id, false);
        } else if let Some(b) = &self.backend {
            b.connect(id);
        }
    }

    /// Double-click on a row: connect unless that node is already active and connected.
    pub fn row_activate(&mut self, id: &str) {
        self.select_profile(Some(id.to_owned()));
        if self.is_active(id) {
            return;
        }
        self.connect(id);
    }

    pub fn disconnect(&mut self) {
        if self.demo {
            self.snapshot.active_id = None;
            self.snapshot.engine = EngineStatus::Stopped;
            self.snapshot.traffic = Traffic::default();
            self.demo_running_at = None;
            self.demo_starting = None;
            self.bump_demo();
        } else if let Some(b) = &self.backend {
            b.disconnect();
        }
    }

    pub fn reconnect(&mut self) {
        if self.demo {
            if let Some(id) = self.snapshot.active_id.clone() {
                self.demo_connect(&id, true);
            }
        } else if let Some(b) = &self.backend {
            b.reconnect();
        }
    }

    fn demo_connect(&mut self, id: &str, force: bool) {
        let Some(profile) = self.snapshot.profile(id).cloned() else {
            return;
        };
        if !force
            && self.snapshot.active_id.as_deref() == Some(id)
            && matches!(self.snapshot.engine, EngineStatus::Running { .. })
        {
            return;
        }
        if !bifrost_core::is_connectable(&profile) {
            self.push_local_toast(
                NoticeKind::Error,
                format!(
                    "{} can't be used with the bundled cores",
                    profile.display_name()
                ),
            );
            return;
        }
        let core = if xray_required(&profile) {
            CoreKind::Xray
        } else {
            CoreKind::SingBox
        };
        self.snapshot.active_id = Some(id.to_owned());
        self.snapshot.selected_id = Some(id.to_owned());
        self.snapshot.engine = EngineStatus::Starting {
            core,
            profile: Some(id.to_owned()),
        };
        self.snapshot.traffic = Traffic::default();
        self.demo_starting = Some(DemoStarting { core });
        self.demo_running_at = Some(self.clock + 0.9);
        self.bump_demo();
    }

    /// Header Connect / Disconnect / Retry button.
    pub fn toggle_connect(&mut self) {
        match &self.snapshot.engine {
            EngineStatus::Running { .. } | EngineStatus::Starting { .. } => self.disconnect(),
            EngineStatus::Failed { .. } => {
                if self.snapshot.active_id.is_some() {
                    self.reconnect();
                } else {
                    self.connect_selected_or_first();
                }
            }
            EngineStatus::Stopped => self.connect_selected_or_first(),
        }
    }

    fn connect_selected_or_first(&mut self) {
        let visible_ids: HashSet<String> = self
            .visible_profiles()
            .into_iter()
            .map(|p| p.id.clone())
            .collect();
        let selected = self
            .snapshot
            .selected_id
            .clone()
            .filter(|id| self.snapshot.profile(id).is_some());
        let active = self
            .snapshot
            .active_id
            .clone()
            .filter(|id| self.snapshot.profile(id).is_some());
        // Prefer what the user can see right now, then fall back to any saved selection.
        let target = selected
            .clone()
            .filter(|id| visible_ids.contains(id))
            .or_else(|| active.clone().filter(|id| visible_ids.contains(id)))
            .or_else(|| self.visible_profiles().first().map(|p| p.id.clone()))
            .or(selected)
            .or(active)
            .or_else(|| self.snapshot.profiles.first().map(|p| p.id.clone()));
        if let Some(id) = target {
            self.connect(&id);
        }
    }

    /// Inspector primary button: connect the selected node, or disconnect when it is active.
    pub fn toggle_selected_connection(&mut self) {
        let Some(p) = self.selected_profile().cloned() else {
            return;
        };
        let active = self.snapshot.active_id.as_deref() == Some(p.id.as_str());
        match &self.snapshot.engine {
            EngineStatus::Running { .. } | EngineStatus::Starting { .. } if active => {
                self.disconnect();
            }
            EngineStatus::Failed { .. } if active => self.reconnect(),
            _ => self.connect(&p.id),
        }
    }

    // ---------------------------------------------------------------------
    // Latency tests
    // ---------------------------------------------------------------------

    pub fn test_visible(&mut self, real: bool) {
        let ids: Vec<String> = self
            .visible_profiles()
            .into_iter()
            .map(|p| p.id.clone())
            .collect();
        self.run_tests(ids, real, true);
    }

    pub fn test_one(&mut self, id: &str, real: bool) {
        self.run_tests(vec![id.to_owned()], real, false);
    }

    fn run_tests(&mut self, ids: Vec<String>, real: bool, _all: bool) {
        if ids.is_empty() {
            self.push_local_toast(NoticeKind::Info, "Nothing to test in this view");
            return;
        }
        if self.demo {
            if real && self.snapshot.busy.real_testing {
                self.push_local_toast(NoticeKind::Info, "A real-delay test is already running");
                return;
            }
            if !real && self.snapshot.busy.tcp_testing {
                self.push_local_toast(NoticeKind::Info, "A TCP test is already running");
                return;
            }
            self.demo_test_seq = self.demo_test_seq.wrapping_add(1);
            for id in &ids {
                self.snapshot.delays.insert(id.clone(), DelayState::Testing);
            }
            if real {
                self.snapshot.busy.real_testing = true;
            } else {
                self.snapshot.busy.tcp_testing = true;
            }
            let span = 0.75 + ((self.demo_test_seq % 5) as f64) * 0.12;
            self.demo_pending_tests.push(DemoPendingTest {
                ids,
                done_at: self.clock + span,
                real,
            });
            self.bump_demo();
        } else if let Some(b) = &self.backend {
            if real {
                b.test_real(ids);
            } else {
                b.test_tcp(ids);
            }
        }
    }

    pub fn clear_delays(&mut self) {
        if self.demo {
            self.snapshot.delays.clear();
            self.demo_pending_tests.clear();
            self.snapshot.busy.tcp_testing = false;
            self.snapshot.busy.real_testing = false;
            self.bump_demo();
        } else if let Some(b) = &self.backend {
            b.clear_delays();
        }
        self.menu = None;
    }

    // ---------------------------------------------------------------------
    // Subscriptions
    // ---------------------------------------------------------------------

    pub fn refresh_subscription(&mut self, id: &str) {
        let Some(sub) = self
            .snapshot
            .subscriptions
            .iter()
            .find(|s| s.id == id)
            .cloned()
        else {
            return;
        };
        if self.demo {
            if sub.kind == SubKind::Local {
                self.push_local_toast(NoticeKind::Info, "Local groups don't need updates");
                return;
            }
            if self.is_refreshing(id) {
                return;
            }
            self.snapshot.busy.refreshing_subs.insert(id.to_owned());
            self.demo_pending_refresh.push(DemoPendingRefresh {
                id: id.to_owned(),
                done_at: self.clock + 1.15,
            });
            self.bump_demo();
        } else if let Some(b) = &self.backend {
            b.refresh_subscription(id);
        }
    }

    pub fn remove_subscription(&mut self, id: &str) {
        if self.demo {
            let Some(sub) = self
                .snapshot
                .subscriptions
                .iter()
                .find(|s| s.id == id)
                .cloned()
            else {
                return;
            };
            let removed_ids: Vec<String> = self
                .snapshot
                .profiles
                .iter()
                .filter(|p| p.sub_id.as_deref() == Some(id))
                .map(|p| p.id.clone())
                .collect();
            self.snapshot.subscriptions.retain(|s| s.id != id);
            self.snapshot
                .profiles
                .retain(|p| p.sub_id.as_deref() != Some(id));
            for pid in &removed_ids {
                self.snapshot.delays.remove(pid);
            }
            self.snapshot.busy.refreshing_subs.remove(id);
            self.demo_pending_refresh.retain(|r| r.id != id);
            if self
                .snapshot
                .selected_id
                .as_ref()
                .is_some_and(|s| removed_ids.contains(s))
            {
                self.snapshot.selected_id = None;
            }
            if self
                .snapshot
                .active_id
                .as_ref()
                .is_some_and(|s| removed_ids.contains(s))
            {
                self.snapshot.active_id = None;
                self.snapshot.engine = EngineStatus::Stopped;
                self.snapshot.traffic = Traffic::default();
                self.demo_running_at = None;
                self.demo_starting = None;
            }
            self.bump_demo();
            self.push_local_toast(NoticeKind::Info, format!("Removed “{}”", sub.name));
        } else if let Some(b) = &self.backend {
            b.remove_subscription(id);
        }
        if self.group_sub_id() == Some(id) {
            self.group = GroupFilter::All;
        }
    }

    pub fn rename_subscription(&mut self, id: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            self.rename_error = Some("Enter a name for this group.".into());
            return;
        }
        if self.demo {
            if let Some(sub) = self.snapshot.subscriptions.iter_mut().find(|s| s.id == id) {
                sub.name = name.to_owned();
            }
            self.bump_demo();
            self.rename_error = None;
            self.end_dialog();
            self.push_local_toast(NoticeKind::Success, format!("Renamed to “{name}”"));
        } else {
            if let Some(b) = &self.backend {
                b.rename_subscription(id, name);
            }
            self.rename_error = None;
            self.end_dialog();
        }
    }

    pub fn delete_profile(&mut self, id: &str) {
        if self.demo {
            let Some(p) = self.snapshot.profile(id).cloned() else {
                return;
            };
            self.snapshot.profiles.retain(|p| p.id != id);
            self.snapshot.delays.remove(id);
            if self.snapshot.selected_id.as_deref() == Some(id) {
                self.snapshot.selected_id = None;
            }
            if self.snapshot.active_id.as_deref() == Some(id) {
                self.snapshot.active_id = None;
                self.snapshot.engine = EngineStatus::Stopped;
                self.snapshot.traffic = Traffic::default();
                self.demo_running_at = None;
                self.demo_starting = None;
            }
            self.bump_demo();
            self.push_local_toast(NoticeKind::Info, format!("Removed “{}”", p.display_name()));
        } else if let Some(b) = &self.backend {
            b.delete_profile(id);
        }
    }

    /// Import text into a (possibly new) local group. Returns `true` when the dialog may close.
    pub fn import_links(&mut self, text: &str, group: &str) -> bool {
        let text = text.trim();
        if text.is_empty() {
            self.import_error = Some("Paste at least one share link (one per line).".into());
            return false;
        }
        let group_name = if group.trim().is_empty() {
            "Manual"
        } else {
            group.trim()
        };
        if self.demo {
            let now = now_unix();
            let mut parsed: Vec<Profile> = Vec::new();
            for item in parse_links(text).into_iter().flatten() {
                parsed.push(item);
            }
            if parsed.is_empty() {
                self.import_error = Some(
                    "No valid share links were found. Supported: vless://, vmess://, trojan://, ss://, hysteria2://, tuic://, wireguard:// …"
                        .into(),
                );
                return false;
            }
            let sub = match self
                .snapshot
                .subscriptions
                .iter()
                .find(|s| s.kind == SubKind::Local && s.name.eq_ignore_ascii_case(group_name))
                .cloned()
            {
                Some(s) => s,
                None => {
                    let sort = self
                        .snapshot
                        .subscriptions
                        .iter()
                        .map(|s| s.sort + 1)
                        .max()
                        .unwrap_or(0);
                    let mut s = Subscription::local(group_name);
                    s.sort = sort;
                    s.updated_at = Some(now);
                    self.snapshot.subscriptions.push(s.clone());
                    s
                }
            };
            let mut added = 0usize;
            let mut skipped = 0usize;
            for mut p in parsed {
                if p.id.is_empty() {
                    p.assign_id();
                }
                if p.added_at == 0 {
                    p.added_at = now;
                }
                p.sub_id = Some(sub.id.clone());
                let duplicate = self
                    .snapshot
                    .profiles
                    .iter()
                    .any(|q| q.id == p.id || q.dedupe_key() == p.dedupe_key());
                if duplicate {
                    skipped += 1;
                } else {
                    self.snapshot.profiles.push(p);
                    added += 1;
                }
            }
            if added == 0 {
                self.import_error = Some("Those links are already in your connection list.".into());
                return false;
            }
            self.bump_demo();
            let mut msg = format!(
                "Imported {added} {} into “{}”",
                if added == 1 { "link" } else { "links" },
                sub.name
            );
            if skipped > 0 {
                msg.push_str(&format!(" · {skipped} duplicate skipped"));
            }
            self.push_local_toast(NoticeKind::Success, msg);
            self.import_error = None;
            true
        } else {
            if let Some(b) = &self.backend {
                b.import_links(text, Some(group_name));
            }
            self.import_error = None;
            self.push_local_toast(
                NoticeKind::Info,
                format!("Importing links into “{group_name}”…"),
            );
            true
        }
    }

    pub fn import_v2rayn(&mut self) {
        if self.demo {
            self.push_local_toast(
                NoticeKind::Success,
                "Imported 3 connections from v2rayN (demo)",
            );
            return;
        }
        if let Some(b) = &self.backend {
            b.import_v2rayn(None);
        }
    }

    // ---------------------------------------------------------------------
    // Dialogs
    // ---------------------------------------------------------------------

    pub fn open_add_sub(&mut self) {
        self.dialog = Dialog::AddSub;
        self.menu = None;
        self.sub_name = TextEdit::new("");
        self.sub_url = TextEdit::new("");
        self.sub_url.focused = true;
        self.sub_error = None;
    }

    pub fn open_import_links(&mut self) {
        self.dialog = Dialog::ImportLinks;
        self.menu = None;
        self.import_text = TextEdit::new("");
        self.import_group = TextEdit::new("Manual");
        self.import_error = None;
    }

    pub fn open_settings(&mut self) {
        self.dialog = Dialog::Settings;
        self.menu = None;
        self.init_settings_draft();
    }

    pub fn open_rename(&mut self, id: &str) {
        let Some(sub) = self.snapshot.subscriptions.iter().find(|s| s.id == id) else {
            return;
        };
        self.dialog = Dialog::RenameSub(id.to_owned());
        self.rename_name = TextEdit::new(sub.name.clone());
        self.rename_name.focused = true;
        self.rename_error = None;
        self.menu = None;
    }

    pub fn open_confirm_delete_sub(&mut self, id: &str) {
        if self.snapshot.subscriptions.iter().any(|s| s.id == id) {
            self.dialog = Dialog::ConfirmDeleteSub(id.to_owned());
            self.menu = None;
        }
    }

    pub fn open_confirm_delete_profile(&mut self, id: &str) {
        if self.snapshot.profile(id).is_some() {
            self.dialog = Dialog::ConfirmDeleteProfile(id.to_owned());
            self.menu = None;
        }
    }

    pub fn close_dialog(&mut self) {
        self.end_dialog();
    }

    /// Closes the active dialog and briefly shields the list from the dismissing click.
    fn end_dialog(&mut self) {
        self.dialog = Dialog::None;
        self.row_guard_until = self.clock + 0.45;
    }

    /// Whether connection rows accept presses right now.
    pub fn rows_clickable(&self) -> bool {
        self.clock >= self.row_guard_until
    }

    fn init_settings_draft(&mut self) {
        let s = &self.snapshot.settings;
        self.s_theme = s.theme;
        self.s_mixed_port = TextEdit::new(s.mixed_port.to_string());
        self.s_api_port = TextEdit::new(s.api_port.to_string());
        self.s_sing_box = TextEdit::new(s.sing_box_path.clone());
        self.s_xray = TextEdit::new(s.xray_path.clone());
        self.s_test_url = TextEdit::new(s.test_url.clone());
        self.s_timeout = TextEdit::new(s.test_timeout_ms.to_string());
        self.s_user_agent = TextEdit::new(s.sub_user_agent.clone());
        self.s_auto_update = TextEdit::new(s.auto_update_hours.to_string());
        self.s_system_proxy = s.system_proxy;
        self.s_bypass_lan = s.bypass_lan;
        self.s_errors = SettingsErrors::default();
    }

    /// Submit the Add-subscription dialog. Returns `true` when accepted.
    pub fn submit_add_sub(&mut self) -> bool {
        let url = self.sub_url.text.trim().to_owned();
        if let Err(msg) = theme::validate_sub_url(&url) {
            self.sub_error = Some(msg.to_owned());
            return false;
        }
        let name = self.sub_name.text.trim().to_owned();
        let name = if name.is_empty() { None } else { Some(name) };
        self.sub_error = None;
        self.end_dialog();
        if self.demo {
            self.demo_add_subscription(url, name);
        } else if let Some(b) = &self.backend {
            b.add_subscription(url, name);
        }
        self.sub_name = TextEdit::new("");
        self.sub_url = TextEdit::new("");
        true
    }

    fn demo_add_subscription(&mut self, url: String, name: Option<String>) {
        let now = now_unix();
        if let Some(existing) = self
            .snapshot
            .subscriptions
            .iter()
            .find(|s| s.kind == SubKind::Remote && s.url == url)
            .cloned()
        {
            self.push_local_toast(
                NoticeKind::Info,
                format!("“{}” is already added — refreshing", existing.name),
            );
            self.refresh_subscription(&existing.id);
            return;
        }
        let title = name.unwrap_or_else(|| theme::suggested_sub_name(&url));
        let sort = self
            .snapshot
            .subscriptions
            .iter()
            .map(|s| s.sort + 1)
            .max()
            .unwrap_or(0);
        let mut sub = Subscription::remote(title.clone(), url);
        sub.sort = sort;
        sub.updated_at = Some(now);
        sub.update_interval_hours = Some(24);
        self.snapshot.subscriptions.push(sub.clone());
        let profiles = demo::synthetic_profiles(&sub, now);
        let n = profiles.len();
        self.snapshot.profiles.extend(profiles);
        self.bump_demo();
        self.push_local_toast(
            NoticeKind::Success,
            format!("Added “{title}” · {n} connections imported"),
        );
    }

    pub fn submit_import(&mut self) -> bool {
        if self.import_links(
            &self.import_text.text.clone(),
            &self.import_group.text.clone(),
        ) {
            self.end_dialog();
            self.import_text = TextEdit::new("");
            true
        } else {
            false
        }
    }

    pub fn submit_rename(&mut self) {
        let Dialog::RenameSub(id) = self.dialog.clone() else {
            return;
        };
        self.rename_subscription(&id, &self.rename_name.text.clone());
    }

    pub fn confirm_delete(&mut self) {
        match self.dialog.clone() {
            Dialog::ConfirmDeleteSub(id) => {
                self.end_dialog();
                self.remove_subscription(&id);
            }
            Dialog::ConfirmDeleteProfile(id) => {
                self.end_dialog();
                self.delete_profile(&id);
            }
            _ => {}
        }
    }

    /// Validate the settings draft, build `Settings` and apply it. Returns `true` on success.
    pub fn submit_settings(&mut self) -> bool {
        let mut errors = SettingsErrors::default();
        let mixed = parse_port(&self.s_mixed_port.text);
        let api = parse_port(&self.s_api_port.text);
        if mixed.is_none() {
            errors.mixed_port = Some("Enter a port between 1 and 65535.".into());
        }
        match api {
            None => errors.api_port = Some("Enter a port between 1 and 65535.".into()),
            Some(a) if Some(a) == mixed => {
                errors.api_port = Some("API port must differ from the mixed port.".into())
            }
            _ => {}
        }
        let test_url = self.s_test_url.text.trim().to_owned();
        if theme::validate_sub_url(&test_url).is_err() {
            errors.test_url = Some("Enter a valid http(s) URL.".into());
        }
        let timeout = self
            .s_timeout
            .text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|v| (500..=60_000).contains(v));
        if timeout.is_none() {
            errors.timeout = Some("500–60000 ms.".into());
        }
        let auto_update = self
            .s_auto_update
            .text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|v| *v <= 168);
        if auto_update.is_none() {
            errors.auto_update = Some("0–168 hours (0 = off).".into());
        }
        let has_errors = errors.mixed_port.is_some()
            || errors.api_port.is_some()
            || errors.test_url.is_some()
            || errors.timeout.is_some()
            || errors.auto_update.is_some();
        self.s_errors = errors;
        if has_errors {
            return false;
        }
        let user_agent = if self.s_user_agent.text.trim().is_empty() {
            Settings::default().sub_user_agent
        } else {
            self.s_user_agent.text.trim().to_owned()
        };
        let new_settings = Settings {
            mixed_port: mixed.unwrap_or(20808),
            api_port: api.unwrap_or(20809),
            sing_box_path: self.s_sing_box.text.trim().to_owned(),
            xray_path: self.s_xray.text.trim().to_owned(),
            test_url,
            test_timeout_ms: timeout.unwrap_or(5000),
            sub_user_agent: user_agent,
            auto_update_hours: auto_update.unwrap_or(0),
            theme: self.s_theme,
            system_proxy: self.s_system_proxy,
            bypass_lan: self.s_bypass_lan,
        };
        self.end_dialog();
        if self.demo {
            self.snapshot.settings = new_settings;
            // Reflect custom core paths in the demo availability list.
            let sb = self.snapshot.settings.sing_box_path.clone();
            if !sb.is_empty() {
                self.snapshot.cores.sing_box = Some(PathBuf::from(sb));
            }
            let xr = self.snapshot.settings.xray_path.clone();
            if !xr.is_empty() {
                self.snapshot.cores.xray = Some(PathBuf::from(xr));
            }
            self.bump_demo();
            self.push_local_toast(NoticeKind::Success, "Settings saved");
        } else if let Some(b) = &self.backend {
            b.update_settings(new_settings);
            self.push_local_toast(NoticeKind::Success, "Settings saved");
        }
        true
    }

    // ---------------------------------------------------------------------
    // Clipboard / links
    // ---------------------------------------------------------------------

    pub fn copy_proxy(&mut self, tx: &mut Tx) {
        let addr = self.snapshot.mixed_addr();
        tx.copy(addr);
        tx.announce("Local proxy address copied", rune::LiveRegion::Polite);
        self.push_local_toast(NoticeKind::Success, "Proxy address copied to clipboard");
    }

    pub fn copy_link(&mut self, id: &str, tx: &mut Tx) {
        let link = if self.demo {
            self.snapshot.profile(id).and_then(demo_link_for)
        } else {
            self.backend.as_ref().and_then(|b| b.copy_link(id))
        };
        match link {
            Some(link) => {
                tx.copy(link);
                tx.announce("Share link copied", rune::LiveRegion::Polite);
                self.push_local_toast(NoticeKind::Success, "Share link copied to clipboard");
            }
            None => {
                self.push_local_toast(
                    NoticeKind::Warning,
                    "No share link available for this connection",
                );
            }
        }
    }

    pub fn copy_address(&mut self, address: &str, tx: &mut Tx) {
        tx.copy(address.to_owned());
        tx.announce("Server address copied", rune::LiveRegion::Polite);
    }

    pub fn paste_into_import(&mut self, tx: &mut Tx) {
        tx.read_clipboard(
            |s: &mut State, content: &rune::ClipboardContent, _tx: &mut Tx| {
                let text = content.text().trim().to_owned();
                if text.is_empty() {
                    s.push_local_toast(NoticeKind::Warning, "The clipboard has no text to paste");
                    return;
                }
                s.import_text.replace_text(text);
                s.import_error = None;
            },
        );
    }

    pub fn theme_dark(&self, system_dark: bool) -> bool {
        match self.ui_dark {
            Some(dark) => dark,
            None => self.snapshot.settings.theme.is_dark(system_dark),
        }
    }
}

fn demo_link_for(p: &Profile) -> Option<String> {
    if let Some(raw) = p
        .raw_link
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(raw.to_owned());
    }
    let scheme = p.protocol.tag();
    let remarks = p.display_name().replace(' ', "%20").replace('#', "%23");
    Some(format!(
        "{scheme}://demo@{}/?remarks=#{}",
        p.endpoint(),
        remarks
    ))
}

fn parse_port(text: &str) -> Option<u16> {
    text.trim().parse::<u16>().ok().filter(|p| *p >= 1)
}

fn demo_latency(id: &str, real: bool, seq: u64, salt: u64) -> u32 {
    let seed = format!("{id}:{seq}:{salt}:{}", if real { "r" } else { "t" });
    let h = fnv1a64(seed.as_bytes());
    if real {
        90 + (h % 360) as u32
    } else {
        14 + (h % 240) as u32
    }
}

/// Apply a custom core path helper used by the settings dialog's "Import from v2rayN" hint.
pub fn display_path(path: &std::path::Path) -> String {
    let text = path.to_string_lossy();
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        if let Ok(rest) = path.strip_prefix(&home) {
            return format!("~/{}", rest.to_string_lossy());
        }
    }
    text.into_owned()
}

// Keep `Protocol` import used by future helpers without warnings.
#[allow(dead_code)]
fn _protocol_tag(p: Protocol) -> &'static str {
    p.tag()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bifrost_core::Notice;

    #[test]
    fn tick_delay_tracks_activity_and_goes_idle() {
        let mut s = State::new();
        // Stopped with nothing pending: no wake loop at all.
        assert_eq!(s.tick_delay(), None);

        // Starting: fast ticks so the transition into Running is noticed promptly.
        s.snapshot.engine = EngineStatus::Starting {
            core: CoreKind::SingBox,
            profile: None,
        };
        assert_eq!(s.tick_delay(), Some(Duration::from_millis(180)));

        // Running: relaxed ticks for traffic updates (~1 s cadence from the backend).
        s.snapshot.engine = EngineStatus::Running {
            core: CoreKind::SingBox,
            since: 1,
        };
        assert_eq!(s.tick_delay(), Some(Duration::from_millis(500)));

        // Busy flags request fast ticks even while stopped.
        s.snapshot.engine = EngineStatus::Stopped;
        s.snapshot.busy.tcp_testing = true;
        assert_eq!(s.tick_delay(), Some(Duration::from_millis(180)));
        s.snapshot.busy.tcp_testing = false;
        assert_eq!(s.tick_delay(), None);

        // Local toasts need fast ticks for their countdown; once gone the app is idle again.
        s.push_local_toast(NoticeKind::Info, "Copied");
        assert_eq!(s.tick_delay(), Some(Duration::from_millis(180)));
        s.local_toasts.clear();
        assert_eq!(s.tick_delay(), None);

        // Backend notices only need the relaxed tick, and stop counting once dismissed.
        s.snapshot.notices.push(Notice {
            id: 7,
            kind: NoticeKind::Info,
            text: "Notice".into(),
        });
        assert_eq!(s.tick_delay(), Some(Duration::from_millis(500)));
        s.dismiss_toast(7);
        assert_eq!(s.tick_delay(), None);
    }
}
