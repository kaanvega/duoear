//! Global hotkeys. They are handled in a callback straight on the shared
//! state, not in the UI loop, so they work while the window is hidden.

use crate::log;
use crate::state::Shared;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Nudge(i32),
    Tick,
    Toggle,
}

/// Every hotkey is Ctrl+Alt+Shift plus one of these keys.
pub const KEYS: &[(Code, &str, Action, &str)] = &[
    (Code::ArrowRight, "Sağ ok", Action::Nudge(5), "gecikme +5 ms"),
    (Code::ArrowLeft, "Sol ok", Action::Nudge(-5), "gecikme -5 ms"),
    (Code::ArrowUp, "Yukarı ok", Action::Nudge(1), "gecikme +1 ms"),
    (Code::ArrowDown, "Aşağı ok", Action::Nudge(-1), "gecikme -1 ms"),
    (Code::KeyT, "T", Action::Tick, "test tıkı aç/kapat"),
    (Code::KeyD, "D", Action::Toggle, "DuoEar aç/kapat"),
];

const PREFIX: &str = "Ctrl+Alt+Shift+";

/// One line per hotkey for the settings section.
pub fn help_lines() -> Vec<String> {
    KEYS.iter().map(|(_, key, _, what)| format!("{PREFIX}{key}: {what}")).collect()
}

/// Keeps the registrations alive; dropping it unregisters everything.
pub struct Hotkeys {
    _manager: GlobalHotKeyManager,
}

/// Registers all hotkeys (on the thread that runs the window loop) and installs
/// the event callback. Hotkeys that cannot be registered are recorded in the
/// shared state and the rest keep working.
pub fn install(shared: &Arc<Shared>) -> Option<Hotkeys> {
    let manager = match GlobalHotKeyManager::new() {
        Ok(m) => m,
        Err(e) => {
            log::event(&format!("hotkeys: manager failed: {e}"));
            shared.lock().hotkey_errors.push("Kısayollar başlatılamadı.".to_string());
            return None;
        }
    };
    let mods = Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT;
    let mut actions: HashMap<u32, Action> = HashMap::new();
    for (code, key, action, _) in KEYS {
        let hotkey = HotKey::new(Some(mods), *code);
        match manager.register(hotkey) {
            Ok(()) => {
                actions.insert(hotkey.id(), *action);
                log::event(&format!("hotkey registered: {PREFIX}{key}"));
            }
            Err(e) => {
                log::event(&format!("hotkey FAILED: {PREFIX}{key}: {e}"));
                shared
                    .lock()
                    .hotkey_errors
                    .push(format!("{PREFIX}{key} kullanılamıyor, başka bir program kullanıyor olabilir."));
            }
        }
    }

    let shared = shared.clone();
    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
        if event.state != HotKeyState::Pressed {
            return;
        }
        let Some(action) = actions.get(&event.id).copied() else { return };
        log::event(&format!("hotkey: {action:?}"));
        match action {
            Action::Nudge(d) => shared.nudge(d),
            Action::Tick => shared.toggle_tick(),
            Action::Toggle => shared.toggle_enabled(),
        }
    }));
    Some(Hotkeys { _manager: manager })
}
