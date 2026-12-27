//! The system tray icon and its menu. Clicks and menu choices are handled in
//! callbacks straight on the shared state (they arrive on the UI thread but
//! must not wait for the app's pump, which sleeps while the window is hidden).
//! The callbacks only change state; the menu itself (check marks, the device
//! submenus) is changed in [`Tray::sync`], called from the app's pump.
//! The tray is where the window is opened and closed: a left click on the icon
//! or the first menu item toggles it.

use crate::autostart;
use crate::hotkeys;
use crate::icon::{self, Face};
use crate::log;
use crate::model::{self, MenuAction, Role};
use crate::state::Shared;
use duoear::{i18n, t};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// A double click would otherwise toggle the window twice.
const CLICK_DEBOUNCE: Duration = Duration::from_millis(300);

/// What the tray menu shows, taken from the shared state by the pump.
pub struct TrayView {
    pub enabled: bool,
    pub tick: bool,
    pub tooltip: String,
    /// Output devices; `None` while the list is being fetched.
    pub devices: Option<Vec<String>>,
    /// The stored device needles in [`Role::ALL`] order (right, left, sink).
    pub needles: [String; 3],
    pub manage_default: bool,
    pub le_low_latency: bool,
    pub autostart: bool,
    /// `(id, name)` of every profile, in list order.
    pub profiles: Vec<(String, String)>,
    pub active_profile: Option<String>,
}

/// What the device submenus were last built from.
type BuiltFrom = (Option<Vec<String>>, [String; 3]);

/// What the profile submenu was last built from: `(id, name)` per profile and the active id.
type ProfilesBuiltFrom = (Vec<(String, String)>, Option<String>);

/// The menu's changing parts. They are made anew when the language changes.
struct Items {
    toggle: CheckMenuItem,
    tick: CheckMenuItem,
    /// One submenu per [`Role`], in [`Role::ALL`] order.
    device_menus: [Submenu; 3],
    /// The check items currently in the device submenus and the state each
    /// should show.
    device_checks: Vec<(CheckMenuItem, bool)>,
    built_from: Option<BuiltFrom>,
    profile_menu: Submenu,
    /// The check items currently in the profile submenu and the state each
    /// should show.
    profile_checks: Vec<(CheckMenuItem, bool)>,
    profiles_built_from: Option<ProfilesBuiltFrom>,
    manage_default: CheckMenuItem,
    le_low_latency: CheckMenuItem,
    /// Only on platforms with an autostart.
    autostart: Option<CheckMenuItem>,
}

pub struct Tray {
    icon: Option<TrayIcon>,
    items: Items,
    /// The language the menu was built in.
    english: bool,
    /// The tooltip and the picture last pushed to the tray, to avoid redundant updates.
    last_tooltip: Option<String>,
    last_face: Option<Face>,
    /// How often the picture was replaced, for the log.
    pub pictures: u32,
}

fn icon_for(face: Face) -> Option<Icon> {
    Icon::from_rgba(icon::rgba(32, face), 32, 32).ok()
}

impl Items {
    fn build(shared: &Arc<Shared>) -> (Menu, Items) {
        let enabled = shared.lock().settings.enabled;
        let toggle = CheckMenuItem::with_id(model::ID_TOGGLE, t!("DuoEar'ı aç/kapat", "DuoEar on/off"), true, enabled, None);
        let tick = CheckMenuItem::with_id(model::ID_TICK, t!("Test tıkı", "Test tick"), enabled, false, None);
        let device_menus = Role::ALL.map(|role| Submenu::new(role.title(), true));
        let profile_menu = Submenu::new(t!("Profiller", "Profiles"), true);
        let manage_default = CheckMenuItem::with_id(
            model::ID_MANAGE_DEFAULT,
            t!("Windows ses çıkışını otomatik yönet", "Manage the Windows output"),
            true,
            shared.lock().settings.manage_default_device,
            None,
        );
        let le_low_latency = CheckMenuItem::with_id(
            model::ID_LE_LOW_LATENCY,
            t!("LE Audio'da düşük gecikme", "Low latency for LE Audio"),
            true,
            shared.lock().settings.le_low_latency,
            None,
        );
        let autostart = autostart::SUPPORTED.then(|| {
            CheckMenuItem::with_id(model::ID_AUTOSTART, t!("Windows ile birlikte başlat", "Start with Windows"), true, shared.lock().autostart, None)
        });
        let menu = Menu::new();
        let items = (|| -> Result<(), tray_icon::menu::Error> {
            menu.append(&MenuItem::with_id(model::ID_SHOW, t!("DuoEar'ı göster/gizle", "Show/hide DuoEar"), true, None))?;
            menu.append(&PredefinedMenuItem::separator())?;
            menu.append(&toggle)?;
            menu.append(&tick)?;
            menu.append(&PredefinedMenuItem::separator())?;

            menu.append(&profile_menu)?;
            let devices = Submenu::new(t!("Cihazlar", "Devices"), true);
            for sub in &device_menus {
                devices.append(sub)?;
            }
            devices.append(&PredefinedMenuItem::separator())?;
            devices.append(&MenuItem::with_id(model::ID_REFRESH, t!("Listeyi yenile", "Refresh the list"), true, None))?;
            menu.append(&devices)?;

            let settings = Submenu::new(t!("Ayarlar", "Settings"), true);
            if let Some(item) = &autostart {
                settings.append(item)?;
            }
            settings.append(&manage_default)?;
            settings.append(&le_low_latency)?;
            menu.append(&settings)?;

            let hotkey_list = Submenu::new(t!("Kısayollar", "Shortcuts"), true);
            for line in hotkeys::help_lines() {
                hotkey_list.append(&MenuItem::new(line, false, None))?;
            }
            menu.append(&hotkey_list)?;

            menu.append(&PredefinedMenuItem::separator())?;
            menu.append(&MenuItem::with_id(model::ID_QUIT, t!("Çıkış", "Quit"), true, None))
        })();
        if let Err(e) = items {
            log::event(&format!("tray: menu failed: {e}"));
        }
        let items = Items {
            toggle,
            tick,
            device_menus,
            device_checks: Vec::new(),
            built_from: None,
            profile_menu,
            profile_checks: Vec::new(),
            profiles_built_from: None,
            manage_default,
            le_low_latency,
            autostart,
        };
        (menu, items)
    }
}

impl Tray {
    /// Must be called on the UI thread once the event loop has started
    /// (`StartCause::Init`).
    pub fn create(shared: &Arc<Shared>, enabled: bool) -> Tray {
        let english = i18n::english();
        let (menu, items) = Items::build(shared);

        let mut builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip(model::tooltip(enabled, shared.lock().settings.offset_ms));
        if let Some(i) = icon_for(Face::still(enabled)) {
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
            // The pointer comes before the click, so the device menus are up to
            // date by the time the menu opens.
            if let TrayIconEvent::Enter { .. } = event {
                click_shared.refresh_devices();
            }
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
            // The menu has already flipped the clicked check item; the next
            // `sync` sets every check from the real state again, so the
            // toggles below work from the shared state, not from the item.
            match model::parse_menu_id(&event.id.0) {
                Some(MenuAction::Toggle) => menu_shared.toggle_enabled(),
                Some(MenuAction::Tick) => menu_shared.toggle_tick(),
                Some(MenuAction::Show) => menu_shared.toggle_window(),
                Some(MenuAction::Quit) => menu_shared.quit(),
                Some(MenuAction::RefreshDevices) => menu_shared.refresh_devices(),
                Some(MenuAction::ToggleAutostart) => {
                    let now = menu_shared.lock().autostart;
                    menu_shared.set_autostart(!now);
                }
                Some(MenuAction::ToggleManageDefault) => {
                    let now = menu_shared.lock().settings.manage_default_device;
                    menu_shared.set_manage_default(!now);
                }
                Some(MenuAction::ToggleLeLowLatency) => {
                    let now = menu_shared.lock().settings.le_low_latency;
                    menu_shared.set_le_low_latency(!now);
                }
                Some(MenuAction::Setup) => menu_shared.open_setup(),
                Some(MenuAction::Profile(id)) => menu_shared.activate_profile(&id),
                Some(MenuAction::Device { role, name }) => menu_shared.choose_device(role, name),
                None => {}
            }
        })));

        Tray {
            icon,
            items,
            english,
            last_tooltip: None,
            last_face: None,
            pictures: 0,
        }
    }

    /// Builds the menu again when the language is not the one it was built in.
    pub fn follow_language(&mut self, shared: &Arc<Shared>) {
        if self.english == i18n::english() {
            return;
        }
        self.english = i18n::english();
        let (menu, items) = Items::build(shared);
        if let Some(icon) = &self.icon {
            icon.set_menu(Some(Box::new(menu)));
        }
        self.items = items;
    }

    pub fn present(&self) -> bool {
        self.icon.is_some()
    }

    /// The middle of the icon on screen in physical px, when the system tells.
    pub fn center(&self) -> Option<(i32, i32)> {
        let r = self.icon.as_ref()?.rect()?;
        // When the icon sits inside Windows' overflow flyout, Shell_NotifyIconGetRect
        // can report an empty rectangle; fall back to the primary monitor instead.
        if r.size.width == 0 || r.size.height == 0 {
            return None;
        }
        let x = r.position.x + f64::from(r.size.width) / 2.0;
        let y = r.position.y + f64::from(r.size.height) / 2.0;
        Some((x as i32, y as i32))
    }

    /// Brings icon colour, tooltip, device submenus and every check mark in
    /// line with the state. Runs on the UI thread on every pump, so it only
    /// does work when something differs.
    pub fn sync(&mut self, view: &TrayView) {
        self.sync_tooltip(view);
        self.sync_devices(view);
        self.sync_profiles(view);
        // A menu flips a check item on click by itself; comparing with the
        // item's own state (not with what was last pushed) undoes that
        // whenever the real state did not follow.
        set_check(&self.items.toggle, view.enabled);
        set_check(&self.items.tick, view.tick);
        if self.items.tick.is_enabled() != view.enabled {
            self.items.tick.set_enabled(view.enabled);
        }
        set_check(&self.items.manage_default, view.manage_default);
        set_check(&self.items.le_low_latency, view.le_low_latency);
        if let Some(item) = &self.items.autostart {
            set_check(item, view.autostart);
        }
        for (item, checked) in self.items.device_checks.iter().chain(&self.items.profile_checks) {
            set_check(item, *checked);
        }
    }

    fn sync_tooltip(&mut self, view: &TrayView) {
        if self.last_tooltip.as_ref() == Some(&view.tooltip) {
            return;
        }
        // Remembered only when it took: while explorer.exe restarts it does
        // not, and the icon comes back with whatever it last accepted.
        if self.icon.as_ref().is_some_and(|tray| tray.set_tooltip(Some(&view.tooltip)).is_ok()) {
            self.last_tooltip = Some(view.tooltip.clone());
        }
    }

    /// Shows this picture. Called many times a second while sound plays; the
    /// icon is only replaced when it would look different.
    pub fn show_face(&mut self, face: Face) {
        if self.last_face == Some(face) {
            return;
        }
        if let (Some(tray), Some(i)) = (&self.icon, icon_for(face)) {
            // As for the tooltip: tried again until it takes.
            if tray.set_icon(Some(i)).is_ok() {
                self.pictures += 1;
                self.last_face = Some(face);
            }
        }
    }

    /// Rebuilds the profile submenu (one check item per profile, then
    /// "Kurulum…") when the profile list or the active profile changed.
    fn sync_profiles(&mut self, view: &TrayView) {
        let key = (view.profiles.clone(), view.active_profile.clone());
        if self.items.profiles_built_from.as_ref() == Some(&key) {
            return;
        }
        self.items.profile_checks.clear();
        while self.items.profile_menu.remove_at(0).is_some() {}
        for entry in model::profile_entries(&view.profiles, view.active_profile.as_deref()) {
            let item = CheckMenuItem::with_id(entry.id, entry.label, true, entry.checked, None);
            if self.items.profile_menu.append(&item).is_ok() {
                self.items.profile_checks.push((item, entry.checked));
            }
        }
        if self.items.profile_checks.is_empty() {
            let _ = self.items.profile_menu.append(&MenuItem::new(t!("(profil yok)", "(no profile)"), false, None));
        }
        let _ = self.items.profile_menu.append(&PredefinedMenuItem::separator());
        let _ = self.items.profile_menu.append(&MenuItem::with_id(model::ID_SETUP, t!("Kurulum…", "Setup…"), true, None));
        log::event(&format!("tray: profile menu built ({} profiles)", view.profiles.len()));
        self.items.profiles_built_from = Some(key);
    }

    /// Rebuilds the three device submenus when the device list or one of the
    /// needles changed since they were last built.
    fn sync_devices(&mut self, view: &TrayView) {
        let unchanged = self.items.built_from.as_ref().is_some_and(|(devices, needles)| {
            devices == &view.devices && needles == &view.needles
        });
        if unchanged {
            return;
        }
        self.items.device_checks.clear();
        for role in Role::ALL {
            let menu = &self.items.device_menus[role.index()];
            while menu.remove_at(0).is_some() {}
            let Some(devices) = &view.devices else {
                let _ = menu.append(&MenuItem::new(t!("(liste yükleniyor)", "(loading the list)"), false, None));
                continue;
            };
            let entries = model::device_entries(role, devices, &view.needles[role.index()], role == Role::Left);
            for entry in entries {
                let item = CheckMenuItem::with_id(entry.id, entry.label, true, entry.checked, None);
                if menu.append(&item).is_ok() {
                    self.items.device_checks.push((item, entry.checked));
                }
            }
            if menu.items().is_empty() {
                let _ = menu.append(&MenuItem::new(t!("(cihaz bulunamadı)", "(no device found)"), false, None));
            }
        }
        log::event(&format!(
            "tray: device menus built ({})",
            match &view.devices {
                Some(d) => format!("{} devices", d.len()),
                None => "list loading".to_string(),
            }
        ));
        self.items.built_from = Some((view.devices.clone(), view.needles.clone()));
    }
}

/// Sets a check item only when it differs, to spare the Win32 call.
fn set_check(item: &CheckMenuItem, checked: bool) {
    if item.is_checked() != checked {
        item.set_checked(checked);
    }
}
