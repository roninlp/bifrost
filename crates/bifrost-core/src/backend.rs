//! The UI's only handle: a non-blocking, thread-safe backend around
//! `PersistedState`, subscription fetching, the engine and latency tests.
//!
//! All commands return immediately. State mutations happen under a short-held
//! mutex, every rebuild bumps `revision` and calls the wake callback *after*
//! releasing locks, persistence runs on a dedicated saver thread and all
//! process/network/filesystem-heavy work happens on worker threads.

use crate::config::{
    PoolOptions, SingleOptions, is_connectable, sing_box_supported, xray_required,
};
use crate::engine::{
    self, CoreAvailability, CoreKind, Engine, EngineEvent, RealTestOptions, Traffic, find_core,
};
use crate::model::{
    Notice, NoticeKind, PersistedState, Profile, Protocol, Settings, SubKind, Subscription,
    TlsMode, now_unix, stable_id,
};
use crate::store::{load_state, save_state};
use crate::subscription::{fetch_subscription, parse_subscription_body};
use crate::v2rayn::import_to_state;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Callback used to tell the UI that a new snapshot is available.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

// ---------------------------------------------------------------------------
// Public snapshot types

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum EngineStatus {
    #[default]
    Stopped,
    Starting {
        core: CoreKind,
        profile: Option<String>,
    },
    Running {
        core: CoreKind,
        since: i64,
    },
    Failed {
        message: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DelayState {
    Testing,
    Ok { ms: u32, real: bool },
    Failed { message: String, real: bool },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Busy {
    pub refreshing_subs: HashSet<String>,
    pub real_testing: bool,
    pub tcp_testing: bool,
    pub importing: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub subscriptions: Vec<Subscription>,
    pub profiles: Vec<Profile>,
    pub settings: Settings,
    pub active_id: Option<String>,
    pub selected_id: Option<String>,
    pub engine: EngineStatus,
    pub traffic: Traffic,
    pub delays: HashMap<String, DelayState>,
    pub busy: Busy,
    pub notices: Vec<Notice>,
    pub logs: Vec<String>,
    pub cores: CoreAvailability,
    pub revision: u64,
}

impl Snapshot {
    pub fn profile(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn connected(&self) -> bool {
        matches!(&self.engine, EngineStatus::Running { .. })
    }

    pub fn engine_core(&self) -> Option<CoreKind> {
        match &self.engine {
            EngineStatus::Running { core, .. } | EngineStatus::Starting { core, .. } => Some(*core),
            _ => None,
        }
    }

    pub fn count_for_sub(&self, sub_id: &str) -> usize {
        self.profiles
            .iter()
            .filter(|p| p.sub_id.as_deref() == Some(sub_id))
            .count()
    }

    pub fn unassigned_count(&self) -> usize {
        self.profiles.iter().filter(|p| p.sub_id.is_none()).count()
    }

    /// `host:port` of the local mixed proxy (always `127.0.0.1`).
    pub fn mixed_addr(&self) -> String {
        format!("127.0.0.1:{}", self.settings.mixed_port)
    }
}

// ---------------------------------------------------------------------------
// Internal state

struct Ctx {
    subscriptions: Vec<Subscription>,
    profiles: Vec<Profile>,
    settings: Settings,
    active_id: Option<String>,
    selected_id: Option<String>,
    engine: EngineStatus,
    traffic: Traffic,
    delays: HashMap<String, DelayState>,
    notices: Vec<Notice>,
    next_notice_id: u64,
    logs: Vec<String>,
    busy_refresh: HashSet<String>,
    busy_real: usize,
    busy_tcp: usize,
    busy_importing: usize,
    cores: CoreAvailability,
    revision: u64,
    snapshot: Snapshot,
}

impl Ctx {
    fn new(state: PersistedState, cores: CoreAvailability) -> Self {
        let mut ctx = Self {
            subscriptions: state.subscriptions,
            profiles: state.profiles,
            settings: state.settings,
            active_id: state.active_id,
            selected_id: state.selected_id,
            engine: EngineStatus::Stopped,
            traffic: Traffic::default(),
            delays: HashMap::new(),
            notices: Vec::new(),
            next_notice_id: 0,
            logs: Vec::new(),
            busy_refresh: HashSet::new(),
            busy_real: 0,
            busy_tcp: 0,
            busy_importing: 0,
            cores,
            revision: 0,
            snapshot: Snapshot::default(),
        };
        ctx.rebuild_snapshot(false);
        ctx
    }

    fn persisted(&self) -> PersistedState {
        PersistedState {
            version: 1,
            subscriptions: self.subscriptions.clone(),
            profiles: self.profiles.clone(),
            settings: self.settings.clone(),
            active_id: self.active_id.clone(),
            selected_id: self.selected_id.clone(),
        }
    }

    fn rebuild_snapshot(&mut self, bump: bool) {
        if bump {
            self.revision = self.revision.saturating_add(1);
        }
        self.snapshot = Snapshot {
            subscriptions: self.subscriptions.clone(),
            profiles: self.profiles.clone(),
            settings: self.settings.clone(),
            active_id: self.active_id.clone(),
            selected_id: self.selected_id.clone(),
            engine: self.engine.clone(),
            traffic: self.traffic,
            delays: self.delays.clone(),
            busy: Busy {
                refreshing_subs: self.busy_refresh.clone(),
                real_testing: self.busy_real > 0,
                tcp_testing: self.busy_tcp > 0,
                importing: self.busy_importing > 0,
            },
            notices: self.notices.clone(),
            logs: self.logs.clone(),
            cores: self.cores.clone(),
            revision: self.revision,
        };
    }

    fn rebuild(&mut self) {
        self.rebuild_snapshot(true);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn short(s: &str, max: usize) -> String {
    let t = s.trim().replace(['\n', '\r'], " ");
    if t.chars().count() <= max {
        return t;
    }
    let cut: String = t.chars().take(max.saturating_sub(1)).collect();
    format!("{cut}…")
}

fn push_notice(ctx: &mut Ctx, kind: NoticeKind, text: impl Into<String>) {
    ctx.next_notice_id = ctx.next_notice_id.saturating_add(1);
    let id = ctx.next_notice_id;
    ctx.notices.push(Notice {
        id,
        kind,
        text: text.into(),
    });
    const MAX_NOTICES: usize = 12;
    if ctx.notices.len() > MAX_NOTICES {
        let drop_n = ctx.notices.len() - MAX_NOTICES;
        ctx.notices.drain(0..drop_n);
    }
}

fn fmt_hms(unix: i64) -> String {
    let secs = unix.rem_euclid(86_400);
    format!(
        "{:02}:{:02}:{:02}",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

fn push_log(ctx: &mut Ctx, line: impl AsRef<str>) {
    let stamp = fmt_hms(now_unix());
    ctx.logs.push(format!("[{stamp}] {}", line.as_ref()));
    const MAX_LOGS: usize = 200;
    if ctx.logs.len() > MAX_LOGS {
        let drop_n = ctx.logs.len() - MAX_LOGS;
        ctx.logs.drain(0..drop_n);
    }
}

fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_string()))
        .filter(|h| !h.trim().is_empty())
        .unwrap_or_else(|| "Subscription".to_string())
}

fn sanitize_settings(mut s: Settings) -> Settings {
    if s.mixed_port == 0 {
        s.mixed_port = 20808;
    }
    if s.api_port == 0 {
        s.api_port = 20809;
    }
    if s.mixed_port == s.api_port {
        s.api_port = if s.mixed_port == 20809 { 20810 } else { 20809 };
        if s.api_port == s.mixed_port {
            s.api_port = s.mixed_port.wrapping_add(1).max(1);
        }
    }
    s.test_timeout_ms = s.test_timeout_ms.clamp(500, 60_000);
    s.sing_box_path = s.sing_box_path.trim().to_string();
    s.xray_path = s.xray_path.trim().to_string();
    s.test_url = s.test_url.trim().to_string();
    if s.test_url.is_empty() {
        s.test_url = Settings::default().test_url;
    }
    s.sub_user_agent = s.sub_user_agent.trim().to_string();
    if s.sub_user_agent.is_empty() {
        s.sub_user_agent = Settings::default().sub_user_agent;
    }
    s
}

// ---------------------------------------------------------------------------
// Saver thread

struct Saver {
    pending: Mutex<Option<PersistedState>>,
    cv: Condvar,
    stop: AtomicBool,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl Saver {
    fn new(dir: PathBuf) -> Arc<Self> {
        let saver = Arc::new(Self {
            pending: Mutex::new(None),
            cv: Condvar::new(),
            stop: AtomicBool::new(false),
            handle: Mutex::new(None),
        });
        let worker = saver.clone();
        if let Ok(handle) = thread::Builder::new()
            .name("bifrost-saver".into())
            .spawn(move || saver_loop(worker, dir))
        {
            *lock(&saver.handle) = Some(handle);
        }
        saver
    }

    fn enqueue(&self, state: PersistedState) {
        let mut pending = lock(&self.pending);
        *pending = Some(state);
        self.cv.notify_one();
    }

    fn shutdown(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.cv.notify_all();
        let handle = lock(&self.handle).take();
        if let Some(h) = handle {
            let _ = h.join();
        }
    }
}

fn saver_loop(saver: Arc<Saver>, dir: PathBuf) {
    loop {
        let next = {
            let mut pending = lock(&saver.pending);
            while pending.is_none() && !saver.stop.load(Ordering::SeqCst) {
                pending = saver.cv.wait(pending).unwrap_or_else(|e| e.into_inner());
            }
            pending.take()
        };
        match next {
            Some(state) => {
                let _ = save_state(&dir, &state);
            }
            None => {
                if saver.stop.load(Ordering::SeqCst) {
                    break;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Inner

struct Inner {
    dir: PathBuf,
    wake: Wake,
    state: Mutex<Ctx>,
    engine: Mutex<Engine>,
    run_dir: PathBuf,
    saver: Arc<Saver>,
    shutdown: AtomicBool,
    system_proxy_applied: AtomicBool,
    proxy_warned: AtomicBool,
    sched_lock: Mutex<()>,
    sched_cv: Condvar,
    sched_running: AtomicBool,
    sched_handle: Mutex<Option<JoinHandle<()>>>,
    active_workers: Mutex<usize>,
    workers_cv: Condvar,
}

struct WorkerToken {
    inner: Arc<Inner>,
}

impl Drop for WorkerToken {
    fn drop(&mut self) {
        let mut count = lock(&self.inner.active_workers);
        *count = count.saturating_sub(1);
        if *count == 0 {
            self.inner.workers_cv.notify_all();
        }
    }
}

fn spawn_tracked<F>(inner: &Arc<Inner>, f: F)
where
    F: FnOnce(Arc<Inner>) + Send + 'static,
{
    {
        let mut count = lock(&inner.active_workers);
        *count += 1;
    }
    let inner2 = inner.clone();
    let spawned = thread::Builder::new()
        .name("bifrost-worker".into())
        .spawn(move || {
            let _token = WorkerToken {
                inner: inner2.clone(),
            };
            f(inner2);
        });
    if spawned.is_err() {
        let mut count = lock(&inner.active_workers);
        *count = count.saturating_sub(1);
        if *count == 0 {
            inner.workers_cv.notify_all();
        }
    }
}

impl Inner {
    /// Mutate state under the lock, optionally persist, rebuild the snapshot,
    /// then call wake() after releasing the lock.
    fn update<F>(&self, persist: bool, f: F)
    where
        F: FnOnce(&mut Ctx),
    {
        {
            let mut ctx = lock(&self.state);
            f(&mut ctx);
            if persist {
                self.saver.enqueue(ctx.persisted());
            }
            ctx.rebuild();
        }
        (self.wake)();
    }

    fn enqueue_save(&self, ctx: &Ctx) {
        self.saver.enqueue(ctx.persisted());
    }

    fn wake_now(&self) {
        (self.wake)();
    }

    fn set_system_proxy(&self, enabled: bool, port: u16) {
        if crate::system_proxy::is_disabled_by_env() {
            self.system_proxy_applied.store(enabled, Ordering::SeqCst);
            return;
        }
        match crate::system_proxy::apply(enabled, port) {
            Ok(()) => {
                self.system_proxy_applied.store(enabled, Ordering::SeqCst);
                if enabled {
                    self.proxy_warned.store(false, Ordering::SeqCst);
                }
            }
            Err(e) => {
                if !enabled {
                    self.system_proxy_applied.store(false, Ordering::SeqCst);
                }
                if !self.proxy_warned.swap(true, Ordering::SeqCst) {
                    self.update(false, |ctx| {
                        push_notice(
                            ctx,
                            NoticeKind::Warning,
                            format!(
                                "System proxy {} failed: {}",
                                if enabled { "enable" } else { "clear" },
                                short(&e, 140)
                            ),
                        );
                    });
                }
            }
        }
    }

    fn clear_proxy_if_applied(&self) {
        if self.system_proxy_applied.swap(false, Ordering::SeqCst) {
            let port = lock(&self.state).settings.mixed_port;
            self.set_system_proxy(false, port);
        }
    }

    // ---- mutations ------------------------------------------------------

    fn add_subscription(self: &Arc<Self>, url: String, name: Option<String>) {
        let url = url.trim().to_string();
        let parsed = url::Url::parse(&url);
        let valid = match &parsed {
            Ok(u) => matches!(u.scheme(), "http" | "https") && u.host_str().is_some(),
            Err(_) => false,
        };
        if !valid {
            self.update(false, |ctx| {
                push_notice(
                    ctx,
                    NoticeKind::Error,
                    "Invalid subscription URL — use an http(s) URL with a host",
                );
            });
            return;
        }
        let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        let allow_rename = name.is_none();
        let default_name = host_of(&url);
        let mut existing: Option<String> = None;
        self.update(true, |ctx| {
            if let Some(sub) = ctx
                .subscriptions
                .iter()
                .find(|s| s.kind == SubKind::Remote && s.url.trim() == url)
            {
                existing = Some(sub.id.clone());
                push_notice(ctx, NoticeKind::Info, "Already added — refreshing");
                return;
            }
            let mut id = stable_id("s", &url);
            let mut n = 2usize;
            while ctx.subscriptions.iter().any(|s| s.id == id) {
                id = format!("{}-{n}", stable_id("s", &url));
                n += 1;
            }
            let sort = ctx
                .subscriptions
                .iter()
                .map(|s| s.sort)
                .max()
                .unwrap_or(0)
                .saturating_add(1);
            let sub = Subscription {
                id,
                name: name.clone().unwrap_or(default_name),
                url: url.clone(),
                kind: SubKind::Remote,
                enabled: true,
                updated_at: None,
                update_interval_hours: None,
                usage: None,
                last_error: None,
                sort,
            };
            ctx.subscriptions.push(sub);
        });
        if let Some(id) = existing {
            self.spawn_fetch(id, false);
        } else if let Some(id) = self.state_snapshot_sub_id(&url) {
            self.spawn_fetch(id, allow_rename);
        }
    }

    fn state_snapshot_sub_id(&self, url: &str) -> Option<String> {
        lock(&self.state)
            .subscriptions
            .iter()
            .find(|s| s.kind == SubKind::Remote && s.url.trim() == url)
            .map(|s| s.id.clone())
    }

    fn refresh_subscription(self: &Arc<Self>, id: &str) {
        let mut spawn = false;
        self.update(false, |ctx| {
            let Some(sub) = ctx.subscriptions.iter().find(|s| s.id == id) else {
                push_notice(ctx, NoticeKind::Warning, "Subscription not found");
                return;
            };
            if sub.kind == SubKind::Local {
                push_notice(ctx, NoticeKind::Warning, "Local groups can't be refreshed");
                return;
            }
            if ctx.busy_refresh.contains(id) {
                return;
            }
            spawn = true;
        });
        if spawn {
            self.spawn_fetch(id.to_string(), false);
        }
    }

    fn refresh_all(self: &Arc<Self>) {
        let ids: Vec<String> = {
            let ctx = lock(&self.state);
            ctx.subscriptions
                .iter()
                .filter(|s| s.kind == SubKind::Remote && s.enabled)
                .map(|s| s.id.clone())
                .collect()
        };
        if ids.is_empty() {
            return;
        }
        spawn_tracked(self, move |inner| {
            for id in ids {
                if inner.shutdown.load(Ordering::SeqCst) {
                    break;
                }
                fetch_sub_blocking(&inner, &id, false);
            }
        });
    }

    fn spawn_fetch(self: &Arc<Self>, id: String, allow_rename: bool) {
        if self.shutdown.load(Ordering::SeqCst) {
            return;
        }
        spawn_tracked(self, move |inner| {
            fetch_sub_blocking(&inner, &id, allow_rename);
        });
    }

    fn remove_subscription(self: &Arc<Self>, id: &str) {
        let mut removed_active = false;
        let mut spawn_stop = false;
        self.update(true, |ctx| {
            let Some(idx) = ctx.subscriptions.iter().position(|s| s.id == id) else {
                return;
            };
            let name = ctx.subscriptions[idx].name.clone();
            ctx.subscriptions.remove(idx);
            let removed_ids: HashSet<String> = ctx
                .profiles
                .iter()
                .filter(|p| p.sub_id.as_deref() == Some(id))
                .map(|p| p.id.clone())
                .collect();
            ctx.profiles.retain(|p| p.sub_id.as_deref() != Some(id));
            if let Some(active) = ctx.active_id.as_deref()
                && removed_ids.contains(active)
            {
                removed_active = true;
            }
            if let Some(sel) = ctx.selected_id.as_deref()
                && removed_ids.contains(sel)
            {
                ctx.selected_id = None;
            }
            if removed_active {
                ctx.active_id = None;
                ctx.selected_id = None;
                ctx.engine = EngineStatus::Stopped;
                ctx.traffic = Traffic::default();
                spawn_stop = true;
            }
            push_notice(ctx, NoticeKind::Info, format!("Removed {name}"));
        });
        if spawn_stop {
            spawn_stop_engine_worker(self);
        }
    }

    fn rename_subscription(&self, id: &str, name: &str) {
        let new_name = name.trim().to_string();
        let mut changed = false;
        self.update(false, |ctx| {
            let Some(sub) = ctx.subscriptions.iter_mut().find(|s| s.id == id) else {
                return;
            };
            if new_name.is_empty() {
                push_notice(ctx, NoticeKind::Warning, "Subscription name can't be empty");
                return;
            }
            if sub.name != new_name {
                sub.name = new_name;
                changed = true;
            }
        });
        if changed {
            let mut ctx = lock(&self.state);
            self.enqueue_save(&ctx);
            ctx.rebuild();
            drop(ctx);
            self.wake_now();
        }
    }

    fn import_links(self: &Arc<Self>, text: &str, group_name: Option<&str>) {
        let parsed = crate::link::parse_links(text);
        let mut ok_profiles = Vec::new();
        let mut errors = 0usize;
        for item in parsed {
            match item {
                Ok(p) => ok_profiles.push(p),
                Err(_) => errors += 1,
            }
        }
        if ok_profiles.is_empty() {
            self.update(false, |ctx| {
                push_notice(
                    ctx,
                    NoticeKind::Error,
                    format!("No valid links found ({errors} skipped)"),
                );
            });
            return;
        }
        let group = group_name
            .map(|g| g.trim().to_string())
            .filter(|g| !g.is_empty())
            .unwrap_or_else(|| "Manual".to_string());
        self.update(true, |ctx| {
            let existing_idx = ctx
                .subscriptions
                .iter()
                .position(|s| s.kind == SubKind::Local && s.name == group);
            let mut created_new = false;
            let sub_id = if let Some(idx) = existing_idx {
                ctx.subscriptions[idx].id.clone()
            } else {
                let base = stable_id("s", &format!("local:{group}"));
                let mut id = base.clone();
                let mut n = 2usize;
                while ctx.subscriptions.iter().any(|s| s.id == id) {
                    id = format!("{base}-{n}");
                    n += 1;
                }
                let sort = ctx
                    .subscriptions
                    .iter()
                    .map(|s| s.sort)
                    .max()
                    .unwrap_or(0)
                    .saturating_add(1);
                ctx.subscriptions.push(Subscription {
                    sort,
                    ..Subscription::local(group.clone())
                });
                if let Some(last) = ctx.subscriptions.last_mut() {
                    last.id = id.clone();
                }
                created_new = true;
                id
            };
            let mut seen_keys: HashSet<String> =
                ctx.profiles.iter().map(|p| p.dedupe_key()).collect();
            let mut used_ids: HashSet<String> = ctx.profiles.iter().map(|p| p.id.clone()).collect();
            let mut imported = 0usize;
            let mut duplicates = 0usize;
            let mut new_profiles = Vec::new();
            for mut p in ok_profiles {
                let key = p.dedupe_key();
                if !seen_keys.insert(key) {
                    duplicates += 1;
                    continue;
                }
                if p.id.trim().is_empty() {
                    p.assign_id();
                }
                if used_ids.contains(&p.id) {
                    let base = p.id.clone();
                    let mut candidate = format!("{base}-2");
                    let mut n = 3usize;
                    while used_ids.contains(&candidate) {
                        candidate = format!("{base}-{n}");
                        n += 1;
                    }
                    p.id = candidate;
                }
                used_ids.insert(p.id.clone());
                p.sub_id = Some(sub_id.clone());
                if p.added_at == 0 {
                    p.added_at = now_unix();
                }
                new_profiles.push(p);
                imported += 1;
            }
            if imported == 0 {
                if created_new {
                    ctx.subscriptions.retain(|s| s.id != sub_id);
                }
                push_notice(
                    ctx,
                    NoticeKind::Error,
                    format!("No new connections imported ({duplicates} duplicates skipped)"),
                );
                return;
            }
            ctx.profiles.extend(new_profiles);
            push_notice(
                ctx,
                NoticeKind::Success,
                format!("Imported {imported} links into {group} ({duplicates} duplicates skipped)"),
            );
        });
    }

    fn delete_profile(self: &Arc<Self>, id: &str) {
        let mut spawn_stop = false;
        self.update(true, |ctx| {
            let before = ctx.profiles.len();
            ctx.profiles.retain(|p| p.id != id);
            if ctx.profiles.len() == before {
                return;
            }
            if ctx.selected_id.as_deref() == Some(id) {
                ctx.selected_id = None;
            }
            if ctx.active_id.as_deref() == Some(id) {
                ctx.active_id = None;
                ctx.selected_id = None;
                ctx.engine = EngineStatus::Stopped;
                ctx.traffic = Traffic::default();
                spawn_stop = true;
            }
        });
        if spawn_stop {
            spawn_stop_engine_worker(self);
        }
    }

    fn select_profile(&self, id: Option<&str>) {
        let mut sel = id.map(str::to_string);
        if let Some(s) = &sel {
            let exists = lock(&self.state).profiles.iter().any(|p| &p.id == s);
            if !exists {
                sel = None;
            }
        }
        self.update(true, |ctx| {
            ctx.selected_id = sel;
        });
    }

    fn copy_link(&self, id: &str) -> Option<String> {
        let profile = lock(&self.state)
            .profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()?;
        if let Some(raw) = profile.raw_link.as_deref().map(str::trim)
            && !raw.is_empty()
        {
            return Some(raw.to_string());
        }
        profile_to_link(&profile)
    }

    // ---- engine ---------------------------------------------------------

    fn connect(self: &Arc<Self>, id: &str) {
        let mut error_notice: Option<String> = None;
        let mut valid = false;
        self.update(true, |ctx| {
            let Some(profile) = ctx.profiles.iter().find(|p| p.id == id).cloned() else {
                error_notice = Some("Connection not found".to_string());
                return;
            };
            if !is_connectable(&profile) {
                error_notice = Some(format!(
                    "{} isn't supported by the bundled cores (unsupported)",
                    profile.display_name()
                ));
                return;
            }
            let core = if xray_required(&profile) {
                CoreKind::Xray
            } else {
                CoreKind::SingBox
            };
            ctx.active_id = Some(id.to_string());
            ctx.selected_id = Some(id.to_string());
            ctx.engine = EngineStatus::Starting {
                core,
                profile: Some(id.to_string()),
            };
            ctx.traffic = Traffic::default();
            valid = true;
        });
        if !valid {
            if let Some(text) = error_notice {
                self.update(false, |ctx| push_notice(ctx, NoticeKind::Error, text));
            }
            return;
        }
        let req = id.to_string();
        spawn_tracked(self, move |inner| {
            run_connect(inner, req);
        });
    }

    fn disconnect(self: &Arc<Self>) {
        self.update(true, |ctx| {
            ctx.active_id = None;
            ctx.engine = EngineStatus::Stopped;
            ctx.traffic = Traffic::default();
            push_log(ctx, "Disconnecting");
        });
        spawn_stop_engine_worker(self);
    }

    fn reconnect(self: &Arc<Self>) {
        let active = { lock(&self.state).active_id.clone() };
        if let Some(id) = active {
            self.connect(&id);
        }
    }

    // ---- latency tests --------------------------------------------------

    fn test_tcp(self: &Arc<Self>, ids: Vec<String>) {
        type TcpTestStart = (Vec<(String, String, u16)>, Settings);
        let mut start: Option<TcpTestStart> = None;
        self.update(false, |ctx| {
            if ctx.busy_tcp > 0 {
                push_notice(ctx, NoticeKind::Info, "A TCP test is already running");
                return;
            }
            let mut list = Vec::new();
            for id in &ids {
                if let Some(p) = ctx.profiles.iter().find(|p| &p.id == id) {
                    ctx.delays.insert(id.clone(), DelayState::Testing);
                    list.push((id.clone(), p.address.clone(), p.port));
                }
            }
            if list.is_empty() {
                return;
            }
            ctx.busy_tcp += 1;
            start = Some((list, ctx.settings.clone()));
        });
        let Some((list, settings)) = start else {
            return;
        };
        spawn_tracked(self, move |inner| {
            let timeout = Duration::from_millis(settings.test_timeout_ms.clamp(500, 60_000) as u64);
            engine::tcp_test(&list, timeout, 32, |id, res| {
                inner.update(false, |ctx| {
                    let state = match res {
                        Ok(ms) => DelayState::Ok { ms, real: false },
                        Err(msg) => DelayState::Failed {
                            message: short(&msg, 80),
                            real: false,
                        },
                    };
                    ctx.delays.insert(id.to_string(), state);
                });
            });
            inner.update(false, |ctx| {
                ctx.busy_tcp = ctx.busy_tcp.saturating_sub(1);
            });
        });
    }

    fn test_real(self: &Arc<Self>, ids: Vec<String>) {
        let mut start: Option<(Vec<Profile>, Settings)> = None;
        self.update(false, |ctx| {
            if ctx.busy_real > 0 {
                push_notice(
                    ctx,
                    NoticeKind::Info,
                    "A real-delay test is already running",
                );
                return;
            }
            let mut list = Vec::new();
            for id in &ids {
                if let Some(p) = ctx.profiles.iter().find(|p| &p.id == id) {
                    if is_connectable(p) {
                        ctx.delays.insert(id.clone(), DelayState::Testing);
                        list.push(p.clone());
                    } else {
                        ctx.delays.insert(
                            id.clone(),
                            DelayState::Failed {
                                message: "unsupported".to_string(),
                                real: true,
                            },
                        );
                    }
                }
            }
            if list.is_empty() {
                return;
            }
            ctx.busy_real += 1;
            start = Some((list, ctx.settings.clone()));
        });
        let Some((profiles, settings)) = start else {
            return;
        };
        let run_dir = self.run_dir.clone();
        spawn_tracked(self, move |inner| {
            let reachable = AtomicUsize::new(0);
            let failed = AtomicUsize::new(0);
            let weak = Arc::downgrade(&inner);
            let on_result = |id: &str, res: Result<u32, String>| {
                match &res {
                    Ok(_) => {
                        reachable.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(_) => {
                        failed.fetch_add(1, Ordering::Relaxed);
                    }
                }
                if let Some(inner) = weak.upgrade() {
                    inner.update(false, |ctx| {
                        let state = match res {
                            Ok(ms) => DelayState::Ok { ms, real: true },
                            Err(msg) => DelayState::Failed {
                                message: short(&msg, 80),
                                real: true,
                            },
                        };
                        ctx.delays.insert(id.to_string(), state);
                    });
                }
            };
            engine::real_test(
                &run_dir,
                &profiles,
                &settings,
                RealTestOptions {
                    concurrency: 0,
                    on_result: &on_result,
                },
            );
            let ok = reachable.load(Ordering::Relaxed);
            let bad = failed.load(Ordering::Relaxed);
            inner.update(false, |ctx| {
                ctx.busy_real = ctx.busy_real.saturating_sub(1);
                push_notice(
                    ctx,
                    if ok > 0 {
                        NoticeKind::Success
                    } else {
                        NoticeKind::Warning
                    },
                    format!("Real test done: {ok} reachable, {bad} failed"),
                );
            });
        });
    }

    fn test_all(self: &Arc<Self>, real: bool) {
        let ids: Vec<String> = {
            let ctx = lock(&self.state);
            ctx.profiles
                .iter()
                .filter(|p| !real || is_connectable(p))
                .map(|p| p.id.clone())
                .collect()
        };
        if ids.is_empty() {
            return;
        }
        if real {
            self.test_real(ids);
        } else {
            self.test_tcp(ids);
        }
    }

    fn clear_delays(&self) {
        self.update(false, |ctx| {
            ctx.delays.clear();
        });
    }

    fn dismiss_notice(&self, id: u64) {
        self.update(false, |ctx| {
            ctx.notices.retain(|n| n.id != id);
        });
    }

    // ---- settings -------------------------------------------------------

    fn update_settings(self: &Arc<Self>, new_settings: Settings) {
        let new_settings = sanitize_settings(new_settings);
        let prev = {
            let mut ctx = lock(&self.state);
            let prev = ctx.settings.clone();
            ctx.settings = new_settings.clone();
            self.enqueue_save(&ctx);
            ctx.rebuild();
            prev
        };
        self.wake_now();
        spawn_tracked(self, move |inner| {
            if inner.shutdown.load(Ordering::SeqCst) {
                return;
            }
            // Recompute core availability (filesystem checks only).
            let settings_now = { lock(&inner.state).settings.clone() };
            let cores = engine::core_available(&settings_now);
            let cores_changed = {
                let ctx = lock(&inner.state);
                ctx.cores != cores
            };
            if cores_changed {
                inner.update(false, |ctx| {
                    ctx.cores = cores;
                });
            }
            let (engine_active, active_id) = {
                let ctx = lock(&inner.state);
                (
                    matches!(
                        &ctx.engine,
                        EngineStatus::Running { .. } | EngineStatus::Starting { .. }
                    ),
                    ctx.active_id.clone(),
                )
            };
            let restart_changed = prev.mixed_port != new_settings.mixed_port
                || prev.api_port != new_settings.api_port
                || prev.sing_box_path != new_settings.sing_box_path
                || prev.xray_path != new_settings.xray_path
                || prev.bypass_lan != new_settings.bypass_lan;
            if engine_active && restart_changed {
                if let Some(id) = active_id {
                    inner.connect(&id);
                }
                return;
            }
            if prev.system_proxy != new_settings.system_proxy {
                if new_settings.system_proxy {
                    if engine_active
                        && matches!(&lock(&inner.state).engine, EngineStatus::Running { .. })
                    {
                        inner.set_system_proxy(true, new_settings.mixed_port);
                    }
                } else {
                    inner.clear_proxy_if_applied();
                }
            }
            if new_settings.auto_update_hours > 0 {
                start_scheduler(&inner);
            } else {
                notify_scheduler(&inner);
            }
        });
    }

    // ---- v2rayN import --------------------------------------------------

    fn import_v2rayn(self: &Arc<Self>, db_path: Option<PathBuf>) {
        self.update(false, |ctx| {
            if ctx.busy_importing > 0 {
                push_notice(ctx, NoticeKind::Info, "A v2rayN import is already running");
                return;
            }
            ctx.busy_importing += 1;
        });
        if lock(&self.state).busy_importing == 0 {
            return;
        }
        spawn_tracked(self, move |inner| {
            let path = db_path.or_else(crate::v2rayn::v2rayn_default_path);
            let Some(path) = path else {
                inner.update(false, |ctx| {
                    ctx.busy_importing = ctx.busy_importing.saturating_sub(1);
                    push_notice(
                        ctx,
                        NoticeKind::Error,
                        "v2rayN database not found — is v2rayN installed?",
                    );
                });
                return;
            };
            let result = {
                let mut ctx = lock(&inner.state);
                let mut pstate = ctx.persisted();
                let res = import_to_state(&mut pstate, &path);
                match res {
                    Ok(summary) => {
                        ctx.subscriptions = pstate.subscriptions;
                        ctx.profiles = pstate.profiles;
                        // Keep runtime active/selected consistent with imported ids.
                        if let Some(a) = ctx.active_id.clone()
                            && !ctx.profiles.iter().any(|p| p.id == a)
                        {
                            ctx.active_id = None;
                        }
                        if let Some(s) = ctx.selected_id.clone()
                            && !ctx.profiles.iter().any(|p| p.id == s)
                        {
                            ctx.selected_id = None;
                        }
                        ctx.busy_importing = ctx.busy_importing.saturating_sub(1);
                        inner.enqueue_save(&ctx);
                        push_notice(
                            &mut ctx,
                            NoticeKind::Success,
                            format!(
                                "Imported {} connections and {} subscriptions from v2rayN ({} skipped)",
                                summary.profiles_added,
                                summary.subscriptions_added,
                                summary.profiles_skipped
                            ),
                        );
                        Ok(())
                    }
                    Err(e) => {
                        ctx.busy_importing = ctx.busy_importing.saturating_sub(1);
                        push_notice(
                            &mut ctx,
                            NoticeKind::Error,
                            format!(
                                "v2rayN import failed: {} — check the database path",
                                short(&e.to_string(), 140)
                            ),
                        );
                        Err(())
                    }
                }
            };
            let _ = result;
            inner.update(false, |ctx| {
                let _ = ctx;
            });
        });
    }

    // ---- shutdown -------------------------------------------------------

    fn shutdown(&self) {
        if self.shutdown.swap(true, Ordering::SeqCst) {
            return;
        }
        // Scheduler first.
        notify_scheduler(self);
        let handle = lock(&self.sched_handle).take();
        if let Some(h) = handle {
            let _ = h.join();
        }
        // Engine child + monitor.
        {
            let mut eng = lock(&self.engine);
            eng.stop();
        }
        // System proxy.
        if self.system_proxy_applied.swap(false, Ordering::SeqCst) {
            let port = lock(&self.state).settings.mixed_port;
            let _ = crate::system_proxy::apply(false, port);
        }
        // Give workers a brief chance to finish, then flush persistence.
        let deadline = Instant::now() + Duration::from_millis(2000);
        let mut count = lock(&self.active_workers);
        while *count > 0 {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let (guard, _) = self
                .workers_cv
                .wait_timeout(count, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            count = guard;
        }
        drop(count);
        self.saver.shutdown();
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// ---------------------------------------------------------------------------
// Backend

#[derive(Clone)]
pub struct Backend {
    inner: Arc<Inner>,
}

impl Backend {
    /// Load persisted state from `dir` (may not exist). Performs no network
    /// or process I/O; discovers core binaries for availability and starts the
    /// auto-update scheduler only when enabled in settings.
    pub fn load(dir: PathBuf, wake: Wake) -> Backend {
        let persisted = load_state(&dir);
        let cores = engine::core_available(&persisted.settings);
        let engine = Engine::new(dir.join("run"), dir.join("logs/core.log"));
        let saver = Saver::new(dir.clone());
        let ctx = Ctx::new(persisted, cores);
        let inner = Arc::new(Inner {
            dir: dir.clone(),
            wake,
            state: Mutex::new(ctx),
            engine: Mutex::new(engine),
            run_dir: dir.join("run"),
            saver,
            shutdown: AtomicBool::new(false),
            system_proxy_applied: AtomicBool::new(false),
            proxy_warned: AtomicBool::new(false),
            sched_lock: Mutex::new(()),
            sched_cv: Condvar::new(),
            sched_running: AtomicBool::new(false),
            sched_handle: Mutex::new(None),
            active_workers: Mutex::new(0),
            workers_cv: Condvar::new(),
        });
        let auto_hours = lock(&inner.state).settings.auto_update_hours;
        if auto_hours > 0 {
            start_scheduler(&inner);
        }
        Backend { inner }
    }

    pub fn snapshot(&self) -> Snapshot {
        lock(&self.inner.state).snapshot.clone()
    }

    pub fn revision(&self) -> u64 {
        lock(&self.inner.state).revision
    }

    pub fn config_dir(&self) -> &Path {
        &self.inner.dir
    }

    pub fn add_subscription(&self, url: String, name: Option<String>) {
        self.inner.add_subscription(url, name);
    }

    pub fn refresh_subscription(&self, id: &str) {
        self.inner.refresh_subscription(id);
    }

    pub fn refresh_all(&self) {
        self.inner.refresh_all();
    }

    pub fn remove_subscription(&self, id: &str) {
        self.inner.remove_subscription(id);
    }

    pub fn rename_subscription(&self, id: &str, name: &str) {
        self.inner.rename_subscription(id, name);
    }

    pub fn import_links(&self, text: &str, group_name: Option<&str>) {
        self.inner.import_links(text, group_name);
    }

    pub fn delete_profile(&self, id: &str) {
        self.inner.delete_profile(id);
    }

    pub fn copy_link(&self, id: &str) -> Option<String> {
        self.inner.copy_link(id)
    }

    pub fn select_profile(&self, id: Option<&str>) {
        self.inner.select_profile(id);
    }

    pub fn connect(&self, id: &str) {
        self.inner.connect(id);
    }

    pub fn disconnect(&self) {
        self.inner.disconnect();
    }

    pub fn reconnect(&self) {
        self.inner.reconnect();
    }

    pub fn test_tcp(&self, ids: Vec<String>) {
        self.inner.test_tcp(ids);
    }

    pub fn test_real(&self, ids: Vec<String>) {
        self.inner.test_real(ids);
    }

    pub fn test_all(&self, real: bool) {
        self.inner.test_all(real);
    }

    pub fn update_settings(&self, settings: Settings) {
        self.inner.update_settings(settings);
    }

    pub fn import_v2rayn(&self, db_path: Option<PathBuf>) {
        self.inner.import_v2rayn(db_path);
    }

    pub fn v2rayn_default_path() -> Option<PathBuf> {
        crate::v2rayn::v2rayn_default_path()
    }

    pub fn dismiss_notice(&self, id: u64) {
        self.inner.dismiss_notice(id);
    }

    pub fn clear_delays(&self) {
        self.inner.clear_delays();
    }

    pub fn core_availability(&self) -> CoreAvailability {
        lock(&self.inner.state).cores.clone()
    }

    /// Stop scheduler, kill engine children, clear an applied system proxy and
    /// flush state. Idempotent; also invoked from `Drop for Inner`.
    pub fn shutdown(&self) {
        self.inner.shutdown();
    }
}

// ---------------------------------------------------------------------------
// Worker implementations

fn engine_callback(inner: &Arc<Inner>) -> Box<dyn Fn(EngineEvent) + Send + Sync> {
    let weak = Arc::downgrade(inner);
    Box::new(move |event| {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        match event {
            EngineEvent::Traffic(t) => {
                inner.update(false, |ctx| {
                    if matches!(&ctx.engine, EngineStatus::Running { .. }) {
                        ctx.traffic = t;
                    }
                });
            }
            EngineEvent::Exited { message } => {
                let msg = short(&message, 160);
                inner.update(false, |ctx| {
                    if matches!(
                        &ctx.engine,
                        EngineStatus::Running { .. } | EngineStatus::Starting { .. }
                    ) {
                        ctx.engine = EngineStatus::Failed {
                            message: msg.clone(),
                        };
                        ctx.traffic = Traffic::default();
                        push_log(ctx, format!("Core exited: {msg}"));
                        push_notice(ctx, NoticeKind::Error, format!("Proxy core exited: {msg}"));
                    }
                });
                inner.clear_proxy_if_applied();
            }
        }
    })
}

fn fail_connect(inner: &Arc<Inner>, profile: &Profile, message: &str) {
    let msg = short(message, 180);
    let display = profile.display_name().to_string();
    let id = profile.id.clone();
    inner.update(false, |ctx| {
        if ctx.active_id.as_deref() == Some(id.as_str()) {
            ctx.engine = EngineStatus::Failed {
                message: msg.clone(),
            };
            ctx.traffic = Traffic::default();
        }
        push_log(ctx, format!("Connection failed: {msg}"));
        push_notice(
            ctx,
            NoticeKind::Error,
            format!("Could not connect to {display}: {msg}"),
        );
    });
}

fn run_connect(inner: Arc<Inner>, id: String) {
    if inner.shutdown.load(Ordering::SeqCst) {
        return;
    }
    let mut eng = lock(&inner.engine);
    if inner.shutdown.load(Ordering::SeqCst) {
        return;
    }
    let plan = {
        let ctx = lock(&inner.state);
        if ctx.active_id.as_deref() != Some(id.as_str()) {
            return;
        }
        let Some(profile) = ctx.profiles.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        let core = if xray_required(&profile) {
            CoreKind::Xray
        } else {
            CoreKind::SingBox
        };
        let sing_profiles: Vec<Profile> = ctx
            .profiles
            .iter()
            .filter(|p| sing_box_supported(p).is_ok())
            .cloned()
            .collect();
        let settings = ctx.settings.clone();
        (profile, core, sing_profiles, settings)
    };
    let (profile, core, sing_profiles, settings) = plan;

    match core {
        CoreKind::SingBox => {
            let bin = match find_core(CoreKind::SingBox, &settings) {
                Ok(b) => b,
                Err(_) => {
                    eng.stop();
                    inner.clear_proxy_if_applied();
                    fail_connect(
                        &inner,
                        &profile,
                        "sing-box core not found — set its path in Settings",
                    );
                    return;
                }
            };
            let mut started = false;
            let can_switch = eng.current_kind() == Some(CoreKind::SingBox)
                && eng.is_pool()
                && eng.mixed_port() == Some(settings.mixed_port)
                && eng.api_port() == Some(settings.api_port)
                && eng.is_running();
            if can_switch && engine::clash_switch(settings.api_port, &id).is_ok() {
                started = true;
            }
            if !started {
                eng.stop();
                inner.clear_proxy_if_applied();
                let opts = PoolOptions {
                    mixed_port: settings.mixed_port,
                    api_port: settings.api_port,
                    active_tag: Some(&id),
                    bypass_lan: settings.bypass_lan,
                };
                let cb = engine_callback(&inner);
                let pool_res =
                    eng.start_pool(&sing_profiles, &opts, &bin, Duration::from_millis(5000), cb);
                match pool_res {
                    Ok(_) => started = true,
                    Err(e) => {
                        let pool_msg = e.to_string();
                        eng.stop();
                        let port_blocked = matches!(&e, engine::EngineError::PortInUse(_));
                        if !port_blocked {
                            // Retry with a single-profile config.
                            match eng.start_singbox_single(
                                &profile,
                                &SingleOptions {
                                    mixed_port: settings.mixed_port,
                                },
                                &bin,
                                Duration::from_millis(5000),
                            ) {
                                Ok(_) => started = true,
                                Err(_) => {
                                    eng.stop();
                                    inner.clear_proxy_if_applied();
                                    fail_connect(&inner, &profile, &pool_msg);
                                    return;
                                }
                            }
                        } else {
                            inner.clear_proxy_if_applied();
                            fail_connect(&inner, &profile, &pool_msg);
                            return;
                        }
                    }
                }
            }
            if !started {
                fail_connect(&inner, &profile, "sing-box failed to start");
                return;
            }
            finish_connect(&inner, &mut eng, &profile, core, &settings);
        }
        CoreKind::Xray => {
            let bin = match find_core(CoreKind::Xray, &settings) {
                Ok(b) => b,
                Err(_) => {
                    eng.stop();
                    inner.clear_proxy_if_applied();
                    fail_connect(
                        &inner,
                        &profile,
                        "xray core not found — set its path in Settings",
                    );
                    return;
                }
            };
            eng.stop();
            inner.clear_proxy_if_applied();
            let opts = SingleOptions {
                mixed_port: settings.mixed_port,
            };
            match eng.start_xray_single(&profile, &opts, &bin, Duration::from_millis(5000)) {
                Ok(()) => finish_connect(&inner, &mut eng, &profile, core, &settings),
                Err(e) => {
                    eng.stop();
                    inner.clear_proxy_if_applied();
                    fail_connect(&inner, &profile, &e.to_string());
                }
            }
        }
    }
}

fn finish_connect(
    inner: &Arc<Inner>,
    eng: &mut Engine,
    profile: &Profile,
    core: CoreKind,
    settings: &Settings,
) {
    let id = profile.id.as_str();
    let active_now = { lock(&inner.state).active_id.clone() };
    if active_now.as_deref() != Some(id) {
        if active_now.is_none() {
            eng.stop();
            inner.update(false, |ctx| {
                if ctx.active_id.is_none() {
                    ctx.engine = EngineStatus::Stopped;
                    ctx.traffic = Traffic::default();
                    push_log(ctx, "Disconnected");
                }
            });
        }
        return;
    }
    if settings.system_proxy {
        inner.set_system_proxy(true, settings.mixed_port);
    }
    let display = profile.display_name().to_string();
    let label = core.label();
    inner.update(false, |ctx| {
        if ctx.active_id.as_deref() == Some(id) {
            ctx.engine = EngineStatus::Running {
                core,
                since: now_unix(),
            };
            ctx.traffic = Traffic::default();
            push_log(ctx, format!("Connected to {display} via {label}"));
        }
    });
}

fn spawn_stop_engine_worker(inner: &Arc<Inner>) {
    if inner.shutdown.load(Ordering::SeqCst) {
        return;
    }
    spawn_tracked(inner, move |inner| {
        // If a newer connect reactivated a profile before we ran, skip: its
        // worker will switch/restart the engine under the op mutex.
        let active = { lock(&inner.state).active_id.clone() };
        if active.is_some() {
            return;
        }
        let mut eng = lock(&inner.engine);
        // Re-check under the engine lock: a connect worker that set active_id
        // after our first check is blocked on the engine lock and will run
        // after this stop, so stopping here is still correct.
        eng.stop();
        drop(eng);
        inner.clear_proxy_if_applied();
        inner.update(false, |ctx| {
            if ctx.active_id.is_none() {
                push_log(ctx, "Disconnected");
            }
        });
    });
}

fn fetch_sub_blocking(inner: &Arc<Inner>, id: &str, allow_rename: bool) {
    if inner.shutdown.load(Ordering::SeqCst) {
        return;
    }
    let (url, ua) = {
        let mut ctx = lock(&inner.state);
        let Some(sub) = ctx.subscriptions.iter().find(|s| s.id == id) else {
            return;
        };
        if sub.kind != SubKind::Remote {
            return;
        }
        let url = sub.url.clone();
        let ua = ctx.settings.sub_user_agent.clone();
        ctx.busy_refresh.insert(id.to_string());
        ctx.rebuild();
        (url, ua)
    };
    inner.wake_now();

    let fetched = match fetch_subscription(&url, &ua) {
        Ok(f) => f,
        Err(e) => {
            let msg = short(&e.to_string(), 140);
            let mut ctx = lock(&inner.state);
            ctx.busy_refresh.remove(id);
            let mut name = String::new();
            if let Some(sub) = ctx.subscriptions.iter_mut().find(|s| s.id == id) {
                sub.last_error = Some(msg.clone());
                name = sub.name.clone();
            }
            if !name.is_empty() {
                push_notice(
                    &mut ctx,
                    NoticeKind::Error,
                    format!("Failed to update {name}: {msg}"),
                );
            }
            inner.enqueue_save(&ctx);
            ctx.rebuild();
            drop(ctx);
            inner.wake_now();
            return;
        }
    };

    let parsed = parse_subscription_body(&fetched);
    let mut new_profiles = Vec::new();
    let mut seen_keys = HashSet::new();
    let mut skipped = 0usize;
    for item in parsed {
        match item {
            Ok(mut p) => {
                if p.id.trim().is_empty() {
                    p.assign_id();
                }
                let key = p.dedupe_key();
                if !seen_keys.insert(key) {
                    skipped += 1;
                    continue;
                }
                p.sub_id = Some(id.to_string());
                if p.added_at == 0 {
                    p.added_at = now_unix();
                }
                new_profiles.push(p);
            }
            Err(_) => skipped += 1,
        }
    }

    let mut need_stop = false;
    {
        let mut ctx = lock(&inner.state);
        ctx.busy_refresh.remove(id);
        let Some(sub_idx) = ctx.subscriptions.iter().position(|s| s.id == id) else {
            inner.enqueue_save(&ctx);
            ctx.rebuild();
            drop(ctx);
            inner.wake_now();
            return;
        };
        if new_profiles.is_empty() {
            let msg = format!("No valid connections ({skipped} skipped)");
            let had_profiles = ctx.profiles.iter().any(|p| p.sub_id.as_deref() == Some(id));
            let name = ctx.subscriptions[sub_idx].name.clone();
            ctx.subscriptions[sub_idx].last_error = Some(msg.clone());
            if fetched.usage.is_some() {
                ctx.subscriptions[sub_idx].usage = fetched.usage;
            }
            if had_profiles {
                push_notice(
                    &mut ctx,
                    NoticeKind::Warning,
                    format!("{name}: {msg} — keeping previous connections"),
                );
            } else {
                push_notice(&mut ctx, NoticeKind::Error, format!("{name}: {msg}"));
            }
        } else {
            let active_id = ctx.active_id.clone();
            let selected_id = ctx.selected_id.clone();
            let removed: Vec<Profile> = ctx
                .profiles
                .iter()
                .filter(|p| p.sub_id.as_deref() == Some(id))
                .cloned()
                .collect();
            let removed_ids: HashSet<String> = removed.iter().map(|p| p.id.clone()).collect();
            let active_key = active_id
                .as_ref()
                .filter(|aid| removed_ids.contains(*aid))
                .and_then(|aid| {
                    removed
                        .iter()
                        .find(|p| &p.id == aid)
                        .map(|p| p.dedupe_key())
                });
            let selected_was_removed = selected_id
                .as_ref()
                .is_some_and(|sid| removed_ids.contains(sid));
            let selected_key = selected_id
                .as_ref()
                .filter(|sid| removed_ids.contains(*sid))
                .and_then(|sid| {
                    removed
                        .iter()
                        .find(|p| &p.id == sid)
                        .map(|p| p.dedupe_key())
                });
            let mut used_ids: HashSet<String> = ctx
                .profiles
                .iter()
                .filter(|p| p.sub_id.as_deref() != Some(id))
                .map(|p| p.id.clone())
                .collect();
            let mut insert_profiles: Vec<Profile> = Vec::new();
            for mut p in new_profiles {
                let key = p.dedupe_key();
                if let Some(old) = removed.iter().find(|old| old.dedupe_key() == key)
                    && !old.id.trim().is_empty()
                    && !used_ids.contains(&old.id)
                {
                    p.id = old.id.clone();
                }
                if p.id.trim().is_empty() || used_ids.contains(&p.id) {
                    let base = if p.id.trim().is_empty() {
                        p.compute_id()
                    } else {
                        p.id.clone()
                    };
                    let mut candidate = base.clone();
                    let mut n = 2usize;
                    while used_ids.contains(&candidate) {
                        candidate = format!("{base}-{n}");
                        n += 1;
                    }
                    p.id = candidate;
                }
                used_ids.insert(p.id.clone());
                insert_profiles.push(p);
            }
            ctx.profiles.retain(|p| p.sub_id.as_deref() != Some(id));
            ctx.profiles.extend(insert_profiles.iter().cloned());
            if let Some(key) = active_key {
                if let Some(np) = insert_profiles.iter().find(|p| p.dedupe_key() == key) {
                    ctx.active_id = Some(np.id.clone());
                } else {
                    ctx.active_id = None;
                    ctx.engine = EngineStatus::Stopped;
                    ctx.traffic = Traffic::default();
                    need_stop = true;
                }
            }
            if selected_was_removed {
                ctx.selected_id = selected_key.and_then(|key| {
                    insert_profiles
                        .iter()
                        .find(|p| p.dedupe_key() == key)
                        .map(|p| p.id.clone())
                });
            }
            let placeholders_host = host_of(&ctx.subscriptions[sub_idx].url);
            let sub = &mut ctx.subscriptions[sub_idx];
            if allow_rename
                && sub.name == placeholders_host
                && let Some(suggested) = fetched
                    .suggested_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                sub.name = suggested.to_string();
            }
            sub.updated_at = Some(now_unix());
            if fetched.usage.is_some() {
                sub.usage = fetched.usage;
            }
            sub.update_interval_hours = fetched.update_interval_hours;
            sub.last_error = None;
            let name = sub.name.clone();
            push_notice(
                &mut ctx,
                NoticeKind::Success,
                format!("Updated {name} — {} connections", insert_profiles.len()),
            );
        }
        inner.enqueue_save(&ctx);
        ctx.rebuild();
    }
    inner.wake_now();
    if need_stop {
        spawn_stop_engine_worker(inner);
    }
}

// ---------------------------------------------------------------------------
// Auto-update scheduler

fn notify_scheduler(inner: &Inner) {
    let _guard = lock(&inner.sched_lock);
    inner.sched_cv.notify_all();
}

fn start_scheduler(inner: &Arc<Inner>) {
    if inner.shutdown.load(Ordering::SeqCst) {
        return;
    }
    if inner.sched_running.swap(true, Ordering::SeqCst) {
        return;
    }
    let weak = Arc::downgrade(inner);
    let worker = Arc::downgrade(inner);
    let spawned = thread::Builder::new()
        .name("bifrost-autoupdate".into())
        .spawn(move || scheduler_loop(worker));
    match spawned {
        Ok(handle) => {
            *lock(&inner.sched_handle) = Some(handle);
        }
        Err(_) => {
            inner.sched_running.store(false, Ordering::SeqCst);
        }
    }
    let _ = weak;
}

fn scheduler_loop(weak: Weak<Inner>) {
    'outer: loop {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        if inner.shutdown.load(Ordering::SeqCst) {
            inner.sched_running.store(false, Ordering::SeqCst);
            return;
        }
        let hours = { lock(&inner.state).settings.auto_update_hours };
        if hours == 0 {
            inner.sched_running.store(false, Ordering::SeqCst);
            return;
        }
        let now = now_unix();
        let due: Vec<String> = {
            let ctx = lock(&inner.state);
            ctx.subscriptions
                .iter()
                .filter(|s| {
                    s.kind == SubKind::Remote && s.enabled && !ctx.busy_refresh.contains(&s.id)
                })
                .filter(|s| {
                    let interval = match s.update_interval_hours {
                        Some(h) if h > 0 => h.min(hours),
                        _ => hours,
                    };
                    match s.updated_at {
                        None => true,
                        Some(t) => now.saturating_sub(t) >= (interval as i64) * 3600,
                    }
                })
                .map(|s| s.id.clone())
                .collect()
        };
        for id in due {
            if inner.shutdown.load(Ordering::SeqCst) {
                drop(inner);
                break 'outer;
            }
            inner.spawn_fetch(id, false);
        }
        // Sleep up to 60 s in short chunks so shutdown/settings changes wake
        // the thread promptly.
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if inner.shutdown.load(Ordering::SeqCst) {
                break;
            }
            let now_i = Instant::now();
            if now_i >= deadline {
                break;
            }
            let hours_now = { lock(&inner.state).settings.auto_update_hours };
            if hours_now == 0 {
                inner.sched_running.store(false, Ordering::SeqCst);
                return;
            }
            let wait = (deadline - now_i).min(Duration::from_millis(200));
            let guard = lock(&inner.sched_lock);
            let _ = inner
                .sched_cv
                .wait_timeout(guard, wait)
                .unwrap_or_else(|e| e.into_inner());
        }
        drop(inner);
    }
}

// ---------------------------------------------------------------------------
// Share-link formatting for copy_link

fn enc(s: &str) -> String {
    utf8_percent_encode(s, NON_ALPHANUMERIC).to_string()
}

fn host_port(p: &Profile) -> String {
    let addr = p.address.trim();
    if addr.contains(':') && !addr.starts_with('[') && !addr.ends_with(']') {
        format!("[{addr}]:{}", p.port)
    } else {
        format!("{addr}:{}", p.port)
    }
}

fn push_opt(q: &mut Vec<String>, key: &str, value: Option<&str>) {
    if let Some(v) = value {
        let t = v.trim();
        if !t.is_empty() {
            q.push(format!("{key}={}", enc(t)));
        }
    }
}

fn tls_query_value(p: &Profile) -> &'static str {
    match p.tls {
        TlsMode::None => "none",
        TlsMode::Tls => "tls",
        TlsMode::Reality => "reality",
    }
}

fn push_stream_params(p: &Profile, q: &mut Vec<String>, force_security: bool, flow: bool) {
    let net = p.network.trim();
    let net = if net.is_empty() { "tcp" } else { net };
    if net != "tcp" {
        q.push(format!("type={}", enc(net)));
    }
    if let Some(ht) = p
        .header_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
    {
        q.push(format!("headerType={}", enc(ht)));
    }
    push_opt(q, "host", p.host.as_deref());
    push_opt(q, "path", p.path.as_deref());
    push_opt(q, "serviceName", p.service_name.as_deref());
    push_opt(q, "mode", p.mode.as_deref());
    if flow {
        push_opt(q, "flow", p.flow.as_deref());
    }
    if force_security || p.tls != TlsMode::None {
        q.push(format!("security={}", tls_query_value(p)));
    }
    push_opt(q, "sni", p.sni.as_deref());
    if !p.alpn.is_empty() {
        q.push(format!("alpn={}", enc(&p.alpn.join(","))));
    }
    push_opt(q, "fp", p.fingerprint.as_deref());
    if p.allow_insecure {
        q.push("allowInsecure=1".to_string());
    }
    push_opt(q, "pbk", p.public_key.as_deref());
    push_opt(q, "sid", p.short_id.as_deref());
    push_opt(q, "spx", p.spider_x.as_deref());
    push_opt(q, "mldsa65Verify", p.mldsa65_verify.as_deref());
    push_opt(q, "ech", p.ech_config_list.as_deref());
    push_opt(q, "extra", p.xhttp_extra.as_deref());
}

fn query_suffix(q: &[String]) -> String {
    if q.is_empty() {
        String::new()
    } else {
        format!("?{}", q.join("&"))
    }
}

fn fragment(p: &Profile) -> String {
    let remarks = p.remarks.trim();
    if remarks.is_empty() {
        String::new()
    } else {
        format!("#{}", enc(remarks))
    }
}

/// Best-effort share-link formatting from structured profile fields.
pub fn profile_to_link(p: &Profile) -> Option<String> {
    match p.protocol {
        Protocol::Vless => {
            let uuid = p.uuid.as_deref()?.trim();
            if uuid.is_empty() {
                return None;
            }
            let mut q = Vec::new();
            let encryption = p
                .encryption
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("none");
            q.push(format!("encryption={}", enc(encryption)));
            push_stream_params(p, &mut q, true, true);
            Some(format!(
                "vless://{}@{}{}{}",
                enc(uuid),
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        Protocol::Trojan => {
            let password = p.password.as_deref()?.trim();
            if password.is_empty() {
                return None;
            }
            let mut q = Vec::new();
            push_stream_params(p, &mut q, true, true);
            Some(format!(
                "trojan://{}@{}{}{}",
                enc(password),
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        Protocol::Vmess => {
            let uuid = p.uuid.as_deref()?.trim();
            if uuid.is_empty() {
                return None;
            }
            let net = p.network.trim();
            let net = if net.is_empty() { "tcp" } else { net };
            let tls = match p.tls {
                TlsMode::None => "",
                TlsMode::Tls => "tls",
                TlsMode::Reality => "reality",
            };
            let mut obj = serde_json::Map::new();
            obj.insert("v".into(), serde_json::json!("2"));
            obj.insert("ps".into(), serde_json::json!(p.remarks));
            obj.insert("add".into(), serde_json::json!(p.address.trim()));
            obj.insert("port".into(), serde_json::json!(p.port.to_string()));
            obj.insert("id".into(), serde_json::json!(uuid));
            obj.insert("aid".into(), serde_json::json!(p.alter_id.to_string()));
            obj.insert(
                "scy".into(),
                serde_json::json!(
                    p.encryption
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("auto")
                ),
            );
            obj.insert("net".into(), serde_json::json!(net));
            obj.insert(
                "type".into(),
                serde_json::json!(
                    p.header_type
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("none")
                ),
            );
            obj.insert(
                "host".into(),
                serde_json::json!(p.host.as_deref().unwrap_or("")),
            );
            obj.insert(
                "path".into(),
                serde_json::json!(p.path.as_deref().unwrap_or("")),
            );
            obj.insert("tls".into(), serde_json::json!(tls));
            obj.insert(
                "sni".into(),
                serde_json::json!(p.sni.as_deref().unwrap_or("")),
            );
            if !p.alpn.is_empty() {
                obj.insert("alpn".into(), serde_json::json!(p.alpn.join(",")));
            }
            if let Some(fp) = p.fingerprint.as_deref().filter(|s| !s.trim().is_empty()) {
                obj.insert("fp".into(), serde_json::json!(fp.trim()));
            }
            if p.allow_insecure {
                obj.insert("allowInsecure".into(), serde_json::json!(true));
            }
            if let Some(v) = p.flow.as_deref().filter(|s| !s.trim().is_empty()) {
                obj.insert("flow".into(), serde_json::json!(v.trim()));
            }
            if let Some(v) = p
                .service_name
                .as_deref()
                .or_else(|| (net == "grpc").then_some(p.path.as_deref()).flatten())
                && !v.trim().is_empty()
            {
                obj.insert("serviceName".into(), serde_json::json!(v.trim()));
            }
            if let Some(v) = p.mode.as_deref().filter(|s| !s.trim().is_empty()) {
                obj.insert("mode".into(), serde_json::json!(v.trim()));
            }
            if let Some(v) = p.public_key.as_deref().filter(|s| !s.trim().is_empty()) {
                obj.insert("pbk".into(), serde_json::json!(v.trim()));
            }
            if let Some(v) = p.short_id.as_deref().filter(|s| !s.trim().is_empty()) {
                obj.insert("sid".into(), serde_json::json!(v.trim()));
            }
            if let Some(v) = p.spider_x.as_deref().filter(|s| !s.trim().is_empty()) {
                obj.insert("spx".into(), serde_json::json!(v.trim()));
            }
            if let Some(v) = p.xhttp_extra.as_deref().filter(|s| !s.trim().is_empty()) {
                obj.insert("extra".into(), serde_json::json!(v.trim()));
            }
            let payload = serde_json::Value::Object(obj).to_string();
            Some(format!("vmess://{}", STANDARD.encode(payload.as_bytes())))
        }
        Protocol::Shadowsocks => {
            let method = p.method.as_deref()?.trim();
            let password = p.password.as_deref()?.trim();
            if method.is_empty() || password.is_empty() {
                return None;
            }
            let userinfo = STANDARD.encode(format!("{}:{}", method.to_ascii_lowercase(), password));
            let mut q = Vec::new();
            if let Some(plugin) = p.plugin.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let combined = match p
                    .plugin_opts
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(opts) => format!("{plugin};{opts}"),
                    None => plugin.to_string(),
                };
                q.push(format!("plugin={}", enc(&combined)));
            }
            Some(format!(
                "ss://{}@{}{}{}",
                userinfo,
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        Protocol::Hysteria2 => {
            let password = p.password.as_deref()?.trim();
            if password.is_empty() {
                return None;
            }
            let mut q = Vec::new();
            push_opt(&mut q, "sni", p.sni.as_deref());
            if p.allow_insecure {
                q.push("insecure=1".to_string());
            }
            if !p.alpn.is_empty() {
                q.push(format!("alpn={}", enc(&p.alpn.join(","))));
            }
            push_opt(&mut q, "fp", p.fingerprint.as_deref());
            push_opt(&mut q, "obfs", p.obfs.as_deref());
            push_opt(&mut q, "obfs-password", p.obfs_password.as_deref());
            if let Some(v) = p.up_mbps {
                q.push(format!("up={v}"));
            }
            if let Some(v) = p.down_mbps {
                q.push(format!("down={v}"));
            }
            push_opt(&mut q, "ports", p.ports.as_deref());
            push_opt(&mut q, "ech", p.ech_config_list.as_deref());
            Some(format!(
                "hysteria2://{}@{}{}{}",
                enc(password),
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        Protocol::Tuic => {
            let uuid = p.uuid.as_deref()?.trim();
            let password = p.password.as_deref()?.trim();
            if uuid.is_empty() || password.is_empty() {
                return None;
            }
            let mut q = Vec::new();
            push_opt(&mut q, "sni", p.sni.as_deref());
            if p.allow_insecure {
                q.push("insecure=1".to_string());
            }
            if !p.alpn.is_empty() {
                q.push(format!("alpn={}", enc(&p.alpn.join(","))));
            }
            push_opt(&mut q, "fp", p.fingerprint.as_deref());
            push_opt(
                &mut q,
                "congestion_control",
                p.congestion_control.as_deref(),
            );
            push_opt(&mut q, "udp_relay_mode", p.udp_relay_mode.as_deref());
            Some(format!(
                "tuic://{}:{}@{}{}{}",
                enc(uuid),
                enc(password),
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        Protocol::AnyTls => {
            let password = p.password.as_deref()?.trim();
            if password.is_empty() {
                return None;
            }
            let mut q = Vec::new();
            push_opt(&mut q, "sni", p.sni.as_deref());
            if p.allow_insecure {
                q.push("insecure=1".to_string());
            }
            if !p.alpn.is_empty() {
                q.push(format!("alpn={}", enc(&p.alpn.join(","))));
            }
            push_opt(&mut q, "fp", p.fingerprint.as_deref());
            Some(format!(
                "anytls://{}@{}{}{}",
                enc(password),
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        Protocol::Socks => {
            let mut userinfo = String::new();
            if let Some(user) = p
                .username
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                userinfo.push_str(&enc(user));
                if let Some(pass) = p
                    .password
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    userinfo.push(':');
                    userinfo.push_str(&enc(pass));
                }
                userinfo.push('@');
            }
            Some(format!(
                "socks5://{}{}{}",
                userinfo,
                host_port(p),
                fragment(p)
            ))
        }
        Protocol::Http => {
            let mut userinfo = String::new();
            let has_creds = p
                .username
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
                || p.password
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|s| !s.is_empty());
            if has_creds {
                userinfo.push_str(&enc(p.username.as_deref().unwrap_or("").trim()));
                userinfo.push(':');
                userinfo.push_str(&enc(p.password.as_deref().unwrap_or("").trim()));
                userinfo.push('@');
            }
            let scheme = if p.tls != TlsMode::None {
                "https"
            } else {
                "http"
            };
            let mut q = Vec::new();
            push_opt(&mut q, "sni", p.sni.as_deref());
            Some(format!(
                "{scheme}://{}{}{}{}",
                userinfo,
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        Protocol::WireGuard => {
            let private = p.private_key.as_deref()?.trim();
            let peer_public = p.peer_public_key.as_deref()?.trim();
            if private.is_empty() || peer_public.is_empty() || p.local_address.is_empty() {
                return None;
            }
            let mut q = Vec::new();
            q.push(format!("publickey={}", enc(peer_public)));
            q.push(format!("address={}", enc(&p.local_address.join(","))));
            if let Some(psk) = p
                .preshared_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                q.push(format!("presharedkey={}", enc(psk)));
            }
            if !p.reserved.is_empty() {
                let reserved: Vec<String> = p.reserved.iter().map(|b| b.to_string()).collect();
                q.push(format!("reserved={}", reserved.join(",")));
            }
            if let Some(mtu) = p.mtu.filter(|m| *m > 0) {
                q.push(format!("mtu={mtu}"));
            }
            Some(format!(
                "wireguard://{}@{}{}{}",
                enc(private),
                host_port(p),
                query_suffix(&q),
                fragment(p)
            ))
        }
        _ => None,
    }
}
