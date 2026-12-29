use super::*;

impl State {
    pub fn open_logs(&mut self) {
        self.dialog = Dialog::Logs;
        self.menu = None;
        self.log_paused = false;
        if !self.demo && let Some(b) = &self.backend {
            b.refresh_core_log();
        }
        self.log_last_refresh = self.clock;
    }

    pub fn open_clash(&mut self) {
        self.dialog = Dialog::Clash;
        self.menu = None;
        self.clash_tab = 0;
        self.clash_paused = false;
        self.clash_error = self.snapshot.clash_error.clone();
        self.clash_filter = TextEdit::new("");
        self.clash_mixin = TextEdit::new(
            self.snapshot
                .settings
                .clash
                .mixin_json
                .clone()
                .unwrap_or_default(),
        );
        self.clash_mixin.focused = false;
        self.clash_selected_group = self.snapshot.clash_proxies.first().map(|g| g.name.clone());
        if !self.demo && let Some(b) = &self.backend {
            b.refresh_clash_connections();
            b.refresh_clash_proxies();
        }
        self.clash_last_conn_refresh = self.clock;
        self.clash_last_proxy_refresh = self.clock;
    }

    pub fn open_shortcuts(&mut self) {
        self.dialog = Dialog::Shortcuts;
        self.recording_shortcut = None;
        self.menu = None;
        self.shortcuts_error = None;
        let hk = self.snapshot.settings.hotkeys.clone();
        self.shortcuts_in_app = hk.in_app_enabled;
        self.shortcuts_global = hk.global_enabled;
        self.rebuild_shortcut_drafts();
    }

    pub(super) fn rebuild_shortcut_drafts(&mut self) {
        let hk = self.snapshot.settings.hotkeys.clone();
        self.shortcut_drafts = HOTKEY_ACTIONS
            .iter()
            .map(|action| {
                let raw = hk
                    .bindings
                    .get(action.id)
                    .cloned()
                    .unwrap_or_else(|| action.default_binding.to_string());
                let text = if raw.trim().is_empty() {
                    String::new()
                } else {
                    display_binding(&raw)
                };
                (action.id.to_string(), TextEdit::new(text))
            })
            .collect();
    }

    pub fn reset_shortcut_drafts(&mut self) {
        self.recording_shortcut = None;
        self.shortcut_drafts = HOTKEY_ACTIONS
            .iter()
            .map(|action| {
                (
                    action.id.to_string(),
                    TextEdit::new(display_binding(action.default_binding)),
                )
            })
            .collect();
        self.shortcuts_error = None;
    }

    pub fn edit_shortcut(&mut self, index: usize) {
        self.shortcuts_error = None;
        self.recording_shortcut = (self.recording_shortcut != Some(index)).then_some(index);
    }

    fn record_binding(&mut self, index: usize, binding: &str) {
        if let Some((id, _)) = self
            .shortcut_drafts
            .iter()
            .enumerate()
            .find_map(|(i, item)| {
                (i != index && !binding.is_empty() && item.1.text == binding).then_some(item)
            })
            && let Some(action) = action_by_id(id)
        {
            self.shortcuts_error = Some(format!(
                "{} {}",
                crate::i18n::t("shortcuts.used"),
                crate::i18n::shortcut_label(action)
            ));
            return;
        }
        if let Some((_, edit)) = self.shortcut_drafts.get_mut(index) {
            *edit = TextEdit::new(display_binding(binding));
        }
        self.recording_shortcut = None;
        self.shortcuts_error = None;
    }

    /// Intercept only while the user is recording. Escape cancels the recording
    /// before the dialog can close, and Tab stays available for focus traversal.
    pub fn capture_shortcut(
        &mut self,
        event: &rune::KeyEvent,
        physical: Option<rune::PhysicalKeyCode>,
        repeat: bool,
    ) -> bool {
        use rune::{Key, Mods};
        let Some(index) = self.recording_shortcut else {
            return false;
        };
        if self.dialog != Dialog::Shortcuts {
            return false;
        }
        if repeat {
            return true;
        }
        if event.key == Key::Tab && matches!(event.mods, Mods::NONE | Mods::SHIFT) {
            self.edit_shortcut(index);
            return false;
        }
        if event.mods.is_empty() {
            match event.key {
                Key::Escape => {
                    self.edit_shortcut(index);
                    return true;
                }
                Key::Backspace | Key::Delete => {
                    self.record_binding(index, "");
                    return true;
                }
                _ => {}
            }
        }
        // Physical keys match Rune's global accelerators on non-US layouts.
        // Headless input and virtual keyboards can provide a logical key only.
        let chord = physical
            .and_then(|code| rune::Shortcut::from_physical_key(code, event.mods).ok())
            .or_else(|| {
                let input = Self::hotkey_input_from_event(event)?;
                let mut raw = String::new();
                for (held, modifier) in [
                    (input.ctrl, "ctrl+"),
                    (input.alt, "alt+"),
                    (input.shift, "shift+"),
                    (input.meta, "super+"),
                ] {
                    if held {
                        raw.push_str(modifier);
                    }
                }
                raw.push_str(if input.key == "+" { "plus" } else { &input.key });
                raw.parse::<rune::Shortcut>().ok()
            });
        let Some(raw) = chord
            .filter(|s| s.require_modifier().is_ok())
            .and_then(|s| normalize_binding(&s.to_string()).ok())
        else {
            self.shortcuts_error = Some(crate::i18n::t("shortcuts.invalid").into());
            return true;
        };
        self.record_binding(index, &raw);
        true
    }

    pub fn save_shortcuts(&mut self) -> bool {
        let mut bindings = std::collections::BTreeMap::new();
        for (id, edit) in &self.shortcut_drafts {
            let raw = edit.text.trim();
            if raw.is_empty() {
                bindings.insert(id.clone(), String::new());
                continue;
            }
            match normalize_binding(raw) {
                Ok(norm) => {
                    bindings.insert(id.clone(), norm);
                }
                Err(e) => {
                    let label = action_by_id(id).map(crate::i18n::shortcut_label).unwrap_or(id.as_str());
                    self.shortcuts_error = Some(format!("{label}: {e}"));
                    return false;
                }
            }
        }
        let mut hk = HotkeySettings {
            in_app_enabled: self.shortcuts_in_app,
            global_enabled: self.shortcuts_global,
            bindings,
        };
        sanitize_hotkeys(&mut hk);
        let conflicts = conflicting_actions(&hk);
        if !conflicts.is_empty() {
            let names: Vec<&str> = conflicts
                .iter()
                .filter_map(|id| action_by_id(id).map(crate::i18n::shortcut_label))
                .collect();
            self.shortcuts_error = Some(format!(
                "Conflicting shortcuts for {}. Choose a different combination.",
                names.join(", ")
            ));
            return false;
        }
        self.shortcuts_error = None;
        let mut settings = self.snapshot.settings.clone();
        settings.hotkeys = hk;
        // An explicit Save also retries registrations denied by the desktop.
        self.registered_hotkeys = None;
        self.apply_settings_change(settings, crate::i18n::t("shortcuts.saved"), true);
        true
    }

    /// Input adapter from Rune key events to the pure-Rust hotkey matcher.
    pub fn hotkey_input_from_event(event: &rune::KeyEvent) -> Option<HotkeyInput> {
        use rune::Key;
        let key = match &event.key {
            Key::Command(' ') => "space".into(),
            Key::Command(c) => c.to_ascii_lowercase().to_string(),
            Key::Text(t) => {
                let trimmed = t.trim();
                if t == " " {
                    "space".to_string()
                } else if trimmed.chars().count() == 1 {
                    trimmed.to_ascii_lowercase()
                } else {
                    return None;
                }
            }
            Key::Function(n) if (1..=24).contains(n) => format!("f{n}"),
            Key::Enter => "enter".to_string(),
            Key::Escape => "escape".to_string(),
            Key::Tab => "tab".to_string(),
            Key::Backspace => "backspace".to_string(),
            Key::Delete => "delete".to_string(),
            Key::Insert => "insert".to_string(),
            Key::Home => "home".to_string(),
            Key::End => "end".to_string(),
            Key::PageUp => "pageup".to_string(),
            Key::PageDown => "pagedown".to_string(),
            Key::Left => "left".to_string(),
            Key::Right => "right".to_string(),
            Key::Up => "up".to_string(),
            Key::Down => "down".to_string(),
            Key::PrintScreen => "printscreen".to_string(),
            _ => return None,
        };
        let (ctrl, meta) = if cfg!(target_os = "macos") {
            (event.mods.ctrl, event.mods.cmd || event.mods.logo)
        } else {
            (event.mods.ctrl || event.mods.cmd, event.mods.logo)
        };
        Some(HotkeyInput {
            ctrl,
            alt: event.mods.alt,
            shift: event.mods.shift,
            meta,
            key,
        })
    }

    pub fn match_in_app_hotkey(&self, event: &rune::KeyEvent) -> Option<HotkeyAction> {
        let hk = &self.snapshot.settings.hotkeys;
        if !hk.in_app_enabled {
            return None;
        }
        let input = Self::hotkey_input_from_event(event)?;
        match_action(hk, &input).copied()
    }

    pub fn trigger_hotkey_by_id(&mut self, id: &str, tx: &mut Tx) {
        if let Some(action) = action_by_id(id) {
            self.trigger_hotkey_action(*action, tx);
        }
    }

    pub fn trigger_hotkey_action(&mut self, action: HotkeyAction, tx: &mut Tx) {
        match action.id {
            "show_window" => self.show_window(),
            "toggle_connection" => self.toggle_connect(),
            "cycle_server" => self.cycle_server(),
            "multi_test" => self.multi_test(),
            "search" => {
                if self.dialog == Dialog::None && self.page == Page::Connections {
                    tx.focus("search", true);
                }
            }
            "toggle_system_proxy" => self.toggle_system_proxy_from_tray(),
            "toggle_tun" => self.toggle_tun_from_tray(),
            "open_routing" => self.open_routing(),
            "open_dns" => self.open_dns(),
            "open_logs" => self.open_logs(),
            "open_clash" => self.open_clash(),
            "open_shortcuts" => self.open_shortcuts(),
            _ => {}
        }
    }

    /// Cycle to the next profile in the current view; connect when the engine was running.
    pub fn cycle_server(&mut self) {
        let visible_ids: Vec<String> = self
            .visible_profiles()
            .into_iter()
            .map(|p| p.id.clone())
            .collect();
        let ids: Vec<String> = if visible_ids.is_empty() {
            self.snapshot.profiles.iter().map(|p| p.id.clone()).collect()
        } else {
            visible_ids
        };
        if ids.is_empty() {
            return;
        }
        let current = self
            .snapshot
            .active_id
            .clone()
            .or_else(|| self.snapshot.selected_id.clone());
        let next_idx = current
            .as_ref()
            .and_then(|id| ids.iter().position(|x| x == id))
            .map(|i| (i + 1) % ids.len())
            .unwrap_or(0);
        let next_id = ids[next_idx].clone();
        let name = self
            .snapshot
            .profile(&next_id)
            .map(|p| p.display_name().to_string())
            .unwrap_or_else(|| "server".to_string());
        let was_running = self.snapshot.connected()
            || matches!(self.snapshot.engine, EngineStatus::Starting { .. });
        self.select_profile(Some(next_id.clone()));
        if was_running {
            self.connect(&next_id);
        } else {
            self.push_local_toast(NoticeKind::Info, format!("Selected {name}"));
        }
    }

    /// Ctrl+E analogue: start real-delay, speed and UDP tests for visible connections.
    pub fn multi_test(&mut self) {
        let ids: Vec<String> = self
            .visible_profiles()
            .into_iter()
            .map(|p| p.id.clone())
            .collect();
        if ids.is_empty() {
            self.push_local_toast(NoticeKind::Info, "No connections in view to test");
            return;
        }
        self.test_visible(true);
        self.test_speed_visible();
        self.test_udp_visible();
        self.push_local_toast(NoticeKind::Info, "Multi-test started");
    }

    /// Register/unregister OS-global shortcuts for the current settings (live mode only).
    pub fn sync_hotkeys(&mut self) {
        if self.demo {
            return;
        }
        let Some(handle) = self.app_handle.clone() else {
            return;
        };
        // Avoid releasing and re-grabbing OS shortcuts on every settings change
        // (including the proxy and TUN shortcuts themselves).
        let hk = &self.snapshot.settings.hotkeys;
        if self.registered_hotkeys.as_ref() == Some(hk) {
            return;
        }
        self.registered_hotkeys = Some(hk.clone());
        for (_, id) in self.hotkey_ids.drain() {
            let _ = handle.unregister_shortcut(id);
        }
        if !hk.global_enabled {
            return;
        }
        let mut errors: Vec<String> = Vec::new();
        for action in HOTKEY_ACTIONS.iter().filter(|a| a.global) {
            let Some(binding) = effective_binding(hk, action.id) else {
                continue;
            };
            let shortcut: rune::Shortcut = match binding.parse() {
                Ok(s) => s,
                Err(_) => {
                    errors.push(format!("{}: invalid shortcut {binding}", action.label));
                    continue;
                }
            };
            let action_id = action.id.to_string();
            let handler = move |s: &mut State, tx: &mut Tx| {
                // Some OS backends consume the key before Rune sees it. Never
                // toggle a connection while the user is editing its binding.
                if s.dialog == Dialog::Shortcuts {
                    if let Some(idx) = s.recording_shortcut {
                        s.record_binding(idx, &binding);
                    }
                    return;
                }
                s.trigger_hotkey_by_id(&action_id, tx);
            };
            match handle.register_shortcut_named(
                shortcut,
                format!("bifrost-{}", action.id),
                action.description.to_string(),
                handler,
            ) {
                Ok(id) => {
                    self.hotkey_ids.insert(action.id.to_string(), id);
                }
                Err(e) => errors.push(format!("{}: {e}", action.label)),
            }
        }
        if let Some(first) = errors.first() {
            let message = if errors.len() == 1 {
                format!("Global shortcut unavailable. {first}")
            } else {
                format!("{} global shortcuts unavailable. {first}", errors.len())
            };
            self.push_local_toast(NoticeKind::Warning, message);
        }
    }

    /// Input adapter for the in-app key handler in `main.rs`.
    pub fn handle_in_app_hotkey(&mut self, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
        if self.dialog != Dialog::None || self.menu.is_some() {
            return false;
        }
        let Some(action) = self.match_in_app_hotkey(event) else {
            return false;
        };
        if !tx.key_repeat() {
            self.trigger_hotkey_action(action, tx);
        }
        true
    }

    // ---- Log viewer -------------------------------------------------------

    pub fn filtered_log_lines(&self) -> (Vec<String>, Option<String>) {
        let source: Vec<String> = if self.log_source_core {
            if self.snapshot.core_log.trim().is_empty() {
                Vec::new()
            } else {
                self.snapshot
                    .core_log
                    .lines()
                    .map(str::to_string)
                    .collect()
            }
        } else {
            self.snapshot.logs.clone()
        };
        filter_log_lines(&source, &self.log_filter.text)
    }

    pub fn clear_logs_action(&mut self) {
        self.snapshot.logs.clear();
        self.snapshot.core_log.clear();
        if self.demo {
            self.bump_demo();
            self.push_local_toast(NoticeKind::Info, "Logs cleared (demo)");
        } else if let Some(b) = &self.backend {
            b.clear_logs();
            self.push_local_toast(NoticeKind::Info, "Logs cleared");
        }
    }

    pub fn refresh_logs_now(&mut self) {
        if self.demo {
            self.log_last_refresh = self.clock;
            self.push_local_toast(NoticeKind::Info, "Demo log refresh");
        } else if let Some(b) = &self.backend {
            b.refresh_core_log();
            self.log_last_refresh = self.clock;
        }
    }

    // ---- Clash live views -------------------------------------------------

    pub fn refresh_clash_now(&mut self) {
        if self.demo {
            self.clash_last_conn_refresh = self.clock;
            self.clash_last_proxy_refresh = self.clock;
            self.clash_error = None;
            self.push_local_toast(NoticeKind::Info, "Demo Clash view refreshed");
        } else if let Some(b) = &self.backend {
            b.refresh_clash_connections();
            b.refresh_clash_proxies();
            self.clash_last_conn_refresh = self.clock;
            self.clash_last_proxy_refresh = self.clock;
        }
    }

    pub fn set_clash_sort(&mut self, idx: usize) {
        let sort = match idx {
            1 => "rule",
            2 => "traffic",
            3 => "chains",
            4 => "age",
            _ => "host",
        };
        if self.snapshot.settings.clash.sort == sort {
            return;
        }
        let mut settings = self.snapshot.settings.clone();
        settings.clash.sort = sort.to_string();
        self.apply_settings_change(settings, "", false);
    }

    pub fn clash_sort_index(&self) -> usize {
        match self.snapshot.settings.clash.sort.as_str() {
            "rule" => 1,
            "traffic" => 2,
            "chains" => 3,
            "age" => 4,
            _ => 0,
        }
    }

    pub fn set_clash_connections_interval(&mut self, ms: u32) {
        let mut settings = self.snapshot.settings.clone();
        if settings.clash.connections_interval_ms == ms {
            return;
        }
        settings.clash.connections_interval_ms = ms;
        self.apply_settings_change(settings, "", false);
    }

    pub fn set_clash_proxies_interval(&mut self, ms: u32) {
        let mut settings = self.snapshot.settings.clone();
        if settings.clash.proxies_interval_ms == ms {
            return;
        }
        settings.clash.proxies_interval_ms = ms;
        self.apply_settings_change(settings, "", false);
    }

    pub fn save_clash_mixin(&mut self) -> bool {
        let raw = self.clash_mixin.text.trim().to_string();
        let mixin = if raw.is_empty() {
            None
        } else {
            match serde_json::from_str::<serde_json::Value>(&raw) {
                Ok(v) if v.is_object() => Some(raw),
                Ok(_) => {
                    self.clash_error = Some("Mixin must be a JSON object.".to_string());
                    return false;
                }
                Err(e) => {
                    self.clash_error = Some(format!("Invalid mixin JSON: {e}"));
                    return false;
                }
            }
        };
        let mut settings = self.snapshot.settings.clone();
        settings.clash.mixin_json = mixin;
        self.clash_error = None;
        self.apply_settings_change(settings, "sing-box mixin saved", true);
        true
    }

    pub fn close_clash_connection_action(&mut self, id: &str) {
        if self.demo {
            self.snapshot.clash_connections.retain(|c| c.id != id);
            self.bump_demo();
            self.push_local_toast(NoticeKind::Success, "Connection closed (demo)");
        } else if let Some(b) = &self.backend {
            b.close_clash_connection(id);
        }
    }

    pub fn close_all_clash_connections_action(&mut self) {
        if self.demo {
            self.snapshot.clash_connections.clear();
            self.bump_demo();
            self.push_local_toast(NoticeKind::Success, "All connections closed (demo)");
        } else if let Some(b) = &self.backend {
            b.close_all_clash_connections();
        }
    }

    pub fn switch_clash_member(&mut self, group: &str, member: &str) {
        if self.demo {
            for g in &mut self.snapshot.clash_proxies {
                if g.name == group {
                    g.now = member.to_string();
                    for m in &mut g.members {
                        m.now = m.name == member;
                    }
                }
            }
            self.bump_demo();
            self.push_local_toast(
                NoticeKind::Success,
                format!("Switched {group} to {member} (demo)"),
            );
        } else if let Some(b) = &self.backend {
            b.switch_clash_proxy(group, member);
        }
    }
}
