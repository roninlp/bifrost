//! Keyboard shortcut definitions, binding parsing and matching.
//!
//! Pure Rust (no Rune dependency) so the UI can adapt its key events and the background
//! global-shortcut registration can share the same persisted binding strings and tests.

use crate::model::HotkeySettings;

/// One shortcut action exposed in the UI and handled by the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HotkeyAction {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    /// Default accelerator; `Mod` maps to Cmd on macOS and Ctrl elsewhere.
    pub default_binding: &'static str,
    /// Whether the action is meaningful as an OS-global shortcut.
    pub global: bool,
}

pub const HOTKEY_ACTIONS: &[HotkeyAction] = &[
    HotkeyAction {
        id: "show_window",
        label: "Show window",
        description: "Bring the Bifrost window to the front",
        default_binding: "Ctrl+Alt+B",
        global: true,
    },
    HotkeyAction {
        id: "toggle_connection",
        label: "Connect / disconnect",
        description: "Toggle the active connection",
        default_binding: "Mod+Shift+C",
        global: true,
    },
    HotkeyAction {
        id: "cycle_server",
        label: "Cycle server",
        description: "Select the next server in the current list (connects when running)",
        default_binding: "Mod+Shift+N",
        global: true,
    },
    HotkeyAction {
        id: "multi_test",
        label: "Multi-test",
        description: "Run real delay, speed and UDP tests for the connections in view",
        default_binding: "Mod+E",
        global: true,
    },
    HotkeyAction {
        id: "search",
        label: "Focus search",
        description: "Focus the connection search field",
        default_binding: "Mod+F",
        global: false,
    },
    HotkeyAction {
        id: "toggle_system_proxy",
        label: "Toggle system proxy",
        description: "Enable or disable the system proxy setting",
        default_binding: "Mod+Shift+P",
        global: true,
    },
    HotkeyAction {
        id: "toggle_tun",
        label: "Toggle TUN",
        description: "Enable or disable TUN mode",
        default_binding: "Mod+Shift+T",
        global: true,
    },
    HotkeyAction {
        id: "open_routing",
        label: "Open routing",
        description: "Open the routing rules window",
        default_binding: "Mod+Shift+R",
        global: false,
    },
    HotkeyAction {
        id: "open_dns",
        label: "Open DNS",
        description: "Open the DNS window",
        default_binding: "Mod+Shift+D",
        global: false,
    },
    HotkeyAction {
        id: "open_logs",
        label: "Open logs",
        description: "Open the log viewer",
        default_binding: "Mod+Shift+L",
        global: false,
    },
    HotkeyAction {
        id: "open_clash",
        label: "Open live connections",
        description: "Open the Clash-style live connections and proxy groups window",
        default_binding: "Mod+Shift+O",
        global: false,
    },
    HotkeyAction {
        id: "open_shortcuts",
        label: "Shortcut help",
        description: "Open this shortcut list",
        default_binding: "Mod+Shift+H",
        global: false,
    },
];

pub fn action_by_id(id: &str) -> Option<&'static HotkeyAction> {
    HOTKEY_ACTIONS.iter().find(|a| a.id == id)
}

pub fn default_binding(id: &str) -> Option<&'static str> {
    action_by_id(id).map(|a| a.default_binding)
}

/// Parsed chord with platform-expanded modifiers.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HotkeyChord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    /// Normalized lowercase key name (`e`, `f`, `f5`, `space`, ...).
    pub key: String,
}

/// Normalized key input from the UI toolkit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HotkeyInput {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    pub key: String,
}

fn normalize_key(raw: &str) -> Result<String, String> {
    let k = raw.trim();
    if k.is_empty() {
        return Err("missing key".to_string());
    }
    let lower = k.to_ascii_lowercase();
    if lower.len() == 1 && lower.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Ok(lower);
    }
    let named = match lower.as_str() {
        "space" | "spacebar" => "space",
        "enter" | "return" => "enter",
        "esc" | "escape" => "escape",
        "tab" => "tab",
        "backspace" => "backspace",
        "delete" | "del" => "delete",
        "insert" | "ins" => "insert",
        "home" => "home",
        "end" => "end",
        "pageup" | "pgup" => "pageup",
        "pagedown" | "pgdn" => "pagedown",
        "left" | "arrowleft" => "left",
        "right" | "arrowright" => "right",
        "up" | "arrowup" => "up",
        "down" | "arrowdown" => "down",
        "comma" => ",",
        "period" | "dot" => ".",
        "slash" => "/",
        "semicolon" => ";",
        "backslash" => "\\",
        "minus" => "-",
        "equal" => "=",
        "plus" => "+",
        "quote" => "'",
        "bracketleft" => "[",
        "bracketright" => "]",
        "backquote" | "grave" => "`",
        "printscreen" | "print" | "prtsc" => "printscreen",
        _ => {
            if let Some(rest) = lower.strip_prefix('f')
                && !rest.is_empty()
                && rest.chars().all(|c| c.is_ascii_digit())
                && let Ok(n) = rest.parse::<u8>()
                && (1..=24).contains(&n)
            {
                return Ok(format!("f{n}"));
            }
            if lower.len() == 1 && lower.chars().all(|c| ",-./;\\=[]`'".contains(c)) {
                return Ok(lower);
            }
            return Err(format!("unknown key '{k}'"));
        }
    };
    Ok(named.to_string())
}

/// Parse an accelerator such as `Mod+Shift+E`, `Ctrl+Alt+B` or `F5`.
pub fn parse_binding(raw: &str) -> Result<HotkeyChord, String> {
    let text = raw.trim();
    if text.is_empty() {
        return Err("binding is empty".to_string());
    }
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut meta = false;
    let mut key: Option<String> = None;
    for part in text.split('+') {
        let token = part.trim();
        if token.is_empty() {
            return Err("empty part in shortcut".to_string());
        }
        let lower = token.to_ascii_lowercase();
        let modifier = match lower.as_str() {
            "ctrl" | "control" => Some((true, false, false, false)),
            "alt" | "option" | "opt" => Some((false, true, false, false)),
            "shift" => Some((false, false, true, false)),
            "cmd" | "command" | "meta" | "super" | "win" | "logo" => {
                Some((false, false, false, true))
            }
            "mod" | "primary" => {
                if cfg!(target_os = "macos") {
                    Some((false, false, false, true))
                } else {
                    Some((true, false, false, false))
                }
            }
            _ => None,
        };
        if let Some((c, a, s, m)) = modifier {
            ctrl |= c;
            alt |= a;
            shift |= s;
            meta |= m;
            continue;
        }
        if key.is_some() {
            return Err(format!("more than one key in '{text}'"));
        }
        key = Some(normalize_key(token)?);
    }
    let Some(key) = key else {
        return Err("shortcut needs a key".to_string());
    };
    let is_function = key.starts_with('f')
        && key[1..].parse::<u8>().map(|n| (1..=24).contains(&n)).unwrap_or(false);
    if !(ctrl || alt || shift || meta) && !is_function && key != "printscreen" {
        return Err("shortcut needs Ctrl, Alt, Shift or Cmd".to_string());
    }
    Ok(HotkeyChord {
        ctrl,
        alt,
        shift,
        meta,
        key,
    })
}

/// Canonical persisted spelling of a binding.
pub fn normalize_binding(raw: &str) -> Result<String, String> {
    let chord = parse_binding(raw)?;
    Ok(format_chord(&chord))
}

fn format_chord(c: &HotkeyChord) -> String {
    let mut parts: Vec<String> = Vec::new();
    if c.ctrl {
        parts.push("Ctrl".to_string());
    }
    if c.alt {
        parts.push("Alt".to_string());
    }
    if c.shift {
        parts.push("Shift".to_string());
    }
    if c.meta {
        parts.push(if cfg!(target_os = "macos") {
            "Cmd".to_string()
        } else {
            "Meta".to_string()
        });
    }
    // A literal + is also the chord separator. Keep the name round-trippable.
    let key = if c.key == "+" {
        "Plus".to_string()
    } else if c.key.len() == 1 {
        c.key.to_ascii_uppercase()
    } else {
        match c.key.as_str() {
            "space" => "Space".to_string(),
            "enter" => "Enter".to_string(),
            "escape" => "Esc".to_string(),
            "pageup" => "PageUp".to_string(),
            "pagedown" => "PageDown".to_string(),
            "backspace" => "Backspace".to_string(),
            "delete" => "Delete".to_string(),
            "insert" => "Insert".to_string(),
            "printscreen" => "PrintScreen".to_string(),
            other if other.starts_with('f') => other.to_ascii_uppercase(),
            other => {
                let mut chars = other.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                    None => String::new(),
                }
            }
        }
    };
    parts.push(key);
    parts.join("+")
}

/// Human-readable binding for display (macOS uses Cmd for the primary modifier).
pub fn display_binding(raw: &str) -> String {
    parse_binding(raw)
        .map(|c| format_chord(&c))
        .unwrap_or_else(|_| raw.trim().to_string())
}

impl HotkeyChord {
    pub fn matches(&self, input: &HotkeyInput) -> bool {
        self.ctrl == input.ctrl
            && self.alt == input.alt
            && self.shift == input.shift
            && self.meta == input.meta
            && self.key == input.key.trim().to_ascii_lowercase()
    }
}

/// Whether `input` matches a binding string (invalid/empty bindings never match).
pub fn matches_binding(raw: &str, input: &HotkeyInput) -> bool {
    parse_binding(raw)
        .map(|c| c.matches(input))
        .unwrap_or(false)
}

/// Effective binding for an action: persisted override when present (empty disables),
/// otherwise the default. Returns `None` when disabled.
pub fn effective_binding(settings: &HotkeySettings, id: &str) -> Option<String> {
    match settings.bindings.get(id) {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(normalize_binding(trimmed).unwrap_or_else(|_| trimmed.to_string()))
            }
        }
        None => default_binding(id).map(display_binding),
    }
}

/// First action whose effective binding matches `input`.
pub fn match_action(settings: &HotkeySettings, input: &HotkeyInput) -> Option<&'static HotkeyAction> {
    for action in HOTKEY_ACTIONS {
        if let Some(binding) = effective_binding(settings, action.id)
            && matches_binding(&binding, input)
        {
            return Some(action);
        }
    }
    None
}

/// Actions with conflicting effective bindings (first duplicate kept, later ones listed).
pub fn conflicting_actions(settings: &HotkeySettings) -> Vec<&'static str> {
    let mut seen: Vec<HotkeyChord> = Vec::new();
    let mut conflicts = Vec::new();
    for action in HOTKEY_ACTIONS {
        let Some(binding) = effective_binding(settings, action.id) else {
            continue;
        };
        let Ok(chord) = parse_binding(&binding) else {
            continue;
        };
        if seen.contains(&chord) {
            conflicts.push(action.id);
        } else {
            seen.push(chord);
        }
    }
    conflicts
}

/// Sanitize persisted overrides: drop unknown actions and invalid/empty-invalid values.
/// An empty string is retained to explicitly disable an action.
pub fn sanitize_hotkeys(h: &mut HotkeySettings) {
    let mut clean = std::collections::BTreeMap::new();
    for (id, raw) in std::mem::take(&mut h.bindings) {
        let Some(action) = action_by_id(&id) else {
            continue;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            clean.insert(id, String::new());
        } else if let Ok(normalized) = normalize_binding(trimmed) {
            // Only persist values that differ from the default.
            if let Some(default) = default_binding(action.id)
                && normalize_binding(default).ok().as_deref() == Some(normalized.as_str())
            {
                continue;
            }
            clean.insert(id, normalized);
        }
    }
    h.bindings = clean;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(ctrl: bool, alt: bool, shift: bool, meta: bool, key: &str) -> HotkeyInput {
        HotkeyInput {
            ctrl,
            alt,
            shift,
            meta,
            key: key.to_string(),
        }
    }

    #[test]
    fn parse_and_normalize_bindings() {
        let chord = parse_binding("mod+e").unwrap();
        if cfg!(target_os = "macos") {
            assert!(chord.meta && !chord.ctrl);
        } else {
            assert!(chord.ctrl && !chord.meta);
        }
        assert_eq!(chord.key, "e");
        assert_eq!(normalize_binding("shift+ctrl+alt+b").unwrap(), "Ctrl+Alt+Shift+B");
        assert_eq!(normalize_binding("f5").unwrap(), "F5");
        assert_eq!(normalize_binding("ctrl+slash").unwrap(), "Ctrl+/");
        assert_eq!(normalize_binding("ctrl+quote").unwrap(), "Ctrl+'");
        let plus = normalize_binding("ctrl+plus").unwrap();
        assert_eq!(normalize_binding(&plus).unwrap(), plus);
        assert!(parse_binding("").is_err());
        assert!(parse_binding("ctrl+").is_err());
        assert!(parse_binding("e").is_err());
        assert!(parse_binding("ctrl+alt+nope").is_err());
        assert_eq!(display_binding("mod+shift+c"), if cfg!(target_os = "macos") { "Shift+Cmd+C" } else { "Ctrl+Shift+C" });
    }

    #[test]
    fn matching_exact_modifiers_and_custom_overrides() {
        let mut settings = HotkeySettings::default();
        // Default multi-test is Mod+E.
        let hit = match_action(&settings, &input(cfg!(not(target_os = "macos")), false, false, cfg!(target_os = "macos"), "e")).unwrap();
        assert_eq!(hit.id, "multi_test");
        // Extra Shift must not match.
        let miss = match_action(
            &settings,
            &input(cfg!(not(target_os = "macos")), false, true, cfg!(target_os = "macos"), "e"),
        );
        assert!(miss.is_none());

        // Custom override and disabling.
        settings.bindings.insert("multi_test".into(), "Alt+M".into());
        assert_eq!(match_action(&settings, &input(false, true, false, false, "m")).unwrap().id, "multi_test");
        settings.bindings.insert("search".into(), String::new());
        assert!(effective_binding(&settings, "search").is_none());
        assert!(match_action(&settings, &input(cfg!(not(target_os = "macos")), false, false, cfg!(target_os = "macos"), "f")).is_none());
    }

    #[test]
    fn sanitize_drops_unknown_invalid_and_defaults_and_detects_conflicts() {
        let mut settings = HotkeySettings::default();
        settings.bindings.insert("bogus".into(), "Ctrl+Q".into());
        settings.bindings.insert("multi_test".into(), "not a chord".into());
        settings.bindings.insert("search".into(), "Mod+F".into()); // equals default
        settings.bindings.insert("open_logs".into(), "alt+m".into()); // conflicts with multi_test override later
        settings.bindings.insert("multi_test".into(), "Alt+M".into());
        sanitize_hotkeys(&mut settings);
        assert!(!settings.bindings.contains_key("bogus"));
        assert!(!settings.bindings.contains_key("search"));
        assert_eq!(settings.bindings.get("multi_test").map(String::as_str), Some("Alt+M"));
        assert_eq!(settings.bindings.get("open_logs").map(String::as_str), Some("Alt+M"));
        // multi_test comes before open_logs in HOTKEY_ACTIONS, so open_logs is the conflict.
        assert_eq!(conflicting_actions(&settings), vec!["open_logs"]);
    }

    #[test]
    fn defaults_are_unique_and_have_required_actions() {
        let settings = HotkeySettings::default();
        assert!(conflicting_actions(&settings).is_empty());
        for id in [
            "show_window",
            "toggle_connection",
            "cycle_server",
            "multi_test",
            "search",
            "toggle_system_proxy",
            "toggle_tun",
            "open_routing",
            "open_dns",
            "open_logs",
            "open_clash",
            "open_shortcuts",
        ] {
            let action = action_by_id(id).unwrap();
            assert!(parse_binding(action.default_binding).is_ok(), "{id}");
        }
    }
}
