//! The system tray icon and its menu. Clicks and menu choices are handled in
//! callbacks straight on the shared state (they arrive on the UI thread but
//! must not wait for the window loop, which sleeps while the window is hidden).

use crate::icon;
use crate::log;
use crate::model;
use crate::state::Shared;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

const ID_TOGGLE: &str = "toggle";
const ID_TICK: &str = "tick";
const ID_SHOW: &str = "show";
const ID_QUIT: &str = "quit";

/// A double click would otherwise toggle the window twice.
const CLICK_DEBOUNCE: Duration = Duration::from_millis(300);

pub struct Tray {
    icon: Option<TrayIcon>,
    toggle: CheckMenuItem,
    /// (enabled, tooltip) last pushed to the tray, to avoid redundant updates.
    last: Option<(bool, String)>,
}

fn icon_for(enabled: bool) -> Option<Icon> {
    Icon::from_rgba(icon::rgba(32, enabled), 32, 32).ok()
}

impl Tray {
    /// Must be called on the UI thread after the window loop has started
    /// (eframe's creation callback is fine).
    pub fn create(shared: &Arc<Shared>, enabled: bool) -> Tray {
        let toggle = CheckMenuItem::with_id(ID_TOGGLE, "DuoEar'ı aç/kapat", true, enabled, None);
        let menu = Menu::new();
        let items = (|| -> Result<(), tray_icon::menu::Error> {
            menu.append(&toggle)?;
            menu.append(&MenuItem::with_id(ID_TICK, "Test tıkı", true, None))?;
            menu.append(&PredefinedMenuItem::separator())?;
            menu.append(&MenuItem::with_id(ID_SHOW, "Pencereyi göster", true, None))?;
            menu.append(&PredefinedMenuItem::separator())?;
            menu.append(&MenuItem::with_id(ID_QUIT, "Çıkış", true, None))
        })();
        if let Err(e) = items {
            log::event(&format!("tray: menu failed: {e}"));
        }

        let mut builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip(model::tooltip(enabled, shared.lock().settings.offset_ms));
        if let Some(i) = icon_for(enabled) {
            builder = builder.with_icon(i);
        }
        let icon = match builder.build() {
            Ok(t) => {
                log::event("tray: created");
                Some(t)
            }
            Err(e) => {
                log::event(&format!("tray: create failed: {e}"));
                None
            }
        };

        let click_shared = shared.clone();
        let last_click: Mutex<Option<Instant>> = Mutex::new(None);
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                let mut last = last_click.lock().unwrap_or_else(|e| e.into_inner());
                if last.is_some_and(|t| t.elapsed() < CLICK_DEBOUNCE) {
                    return;
                }
                *last = Some(Instant::now());
                log::event("tray: left click");
                click_shared.toggle_window();
            }
        }));

        let menu_shared = shared.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            log::event(&format!("tray: menu {}", event.id.0));
            match event.id.0.as_str() {
                ID_TOGGLE => menu_shared.toggle_enabled(),
                ID_TICK => menu_shared.toggle_tick(),
                ID_SHOW => menu_shared.show_window(),
                ID_QUIT => menu_shared.quit(),
                _ => {}
            }
        })));

        Tray { icon, toggle, last: None }
    }

    pub fn present(&self) -> bool {
        self.icon.is_some()
    }

    /// Brings icon colour, tooltip and the menu check in line with the state.
    pub fn sync(&mut self, enabled: bool, tooltip: String) {
        let key = (enabled, tooltip);
        if self.last.as_ref() == Some(&key) {
            return;
        }
        // The menu flips the check on click by itself; this makes it follow the real state.
        self.toggle.set_checked(enabled);
        if let Some(tray) = &self.icon {
            let _ = tray.set_tooltip(Some(&key.1));
            if self.last.as_ref().map(|l| l.0) != Some(enabled) {
                if let Some(i) = icon_for(enabled) {
                    let _ = tray.set_icon(Some(i));
                }
            }
        }
        self.last = Some(key);
    }
}
