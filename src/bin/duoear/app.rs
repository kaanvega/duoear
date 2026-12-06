//! The eframe application: window contents plus the per-pass `logic` hook that
//! keeps the tray in sync and carries out window commands, also while the
//! window is hidden.

use crate::autostart;
use crate::hotkeys::{self, Hotkeys};
use crate::log;
use crate::model::{self, StatusLine, Tone};
use crate::state::{Shared, WindowCmd};
use crate::tray::Tray;
use eframe::egui::{self, Color32, RichText};
use std::sync::Arc;
use std::time::Duration;

const GREEN: Color32 = Color32::from_rgb(46, 160, 67);
const AMBER: Color32 = Color32::from_rgb(218, 148, 20);
const RED: Color32 = Color32::from_rgb(214, 58, 58);
const GREY: Color32 = Color32::from_rgb(140, 140, 140);

pub struct App {
    shared: Arc<Shared>,
    tray: Tray,
    _hotkeys: Option<Hotkeys>,
    /// Started with --minimized: hide again once the first frames are out.
    start_hidden: bool,
    frames: u32,
    autostart_on: bool,
    autostart_error: Option<String>,
}

impl App {
    pub fn new(shared: Arc<Shared>, tray: Tray, hotkeys: Option<Hotkeys>, start_hidden: bool) -> Self {
        let visible = !start_hidden;
        shared.lock().window_visible = visible;
        App {
            shared,
            tray,
            _hotkeys: hotkeys,
            start_hidden,
            frames: 0,
            autostart_on: autostart::SUPPORTED && autostart::is_enabled(),
            autostart_error: None,
        }
    }
}

/// Slightly larger text and a bit more air than egui's defaults.
pub fn apply_style(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        for font in style.text_styles.values_mut() {
            font.size *= 1.15;
        }
        style.spacing.item_spacing = egui::vec2(8.0, 7.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
    });
}

impl eframe::App for App {
    /// Runs before every UI pass and, while the window is hidden, whenever a
    /// repaint is requested (tray, hotkeys and helper threads all request one).
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frames += 1;
        self.shared.refresh_status();

        // Window commands from the tray, hotkeys and second launches.
        let (cmd, quitting, was_visible) = {
            let mut c = self.shared.lock();
            (c.window_cmd.take(), c.quitting, c.window_visible)
        };
        let hidden_at_start = self.start_hidden && self.frames == 2;
        let mut visible = was_visible;
        match cmd {
            Some(WindowCmd::Show) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                visible = true;
            }
            Some(WindowCmd::Hide) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                visible = false;
            }
            Some(WindowCmd::Close) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            None => {}
        }
        // eframe shows the window itself after the very first frame; --minimized
        // takes it away again on the second.
        if hidden_at_start && cmd.is_none() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            visible = false;
            log::event("started minimized: window hidden");
        }
        // A minimised window counts as "not shown" so the tray click restores it.
        if visible && ctx.input(|i| i.viewport().minimized.unwrap_or(false)) {
            visible = false;
        }
        self.shared.lock().window_visible = visible;

        // The X button hides to the tray instead of quitting (or quits when
        // there is no tray icon, so the program cannot become unreachable).
        if ctx.input(|i| i.viewport().close_requested()) && !quitting {
            if self.tray.present() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                self.shared.lock().window_visible = false;
                log::event("window closed to tray");
            } else {
                self.shared.quit();
            }
        }
        if self.start_hidden && self.frames == 1 {
            // Make sure a second pass happens even if nothing else asks for one.
            ctx.request_repaint();
        }

        let (enabled, offset) = {
            let c = self.shared.lock();
            (c.settings.enabled, c.settings.offset_ms)
        };
        self.tray.sync(enabled, model::tooltip(enabled, offset));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Status read-outs change on their own (hot-plug), so poll gently while shown.
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                self.contents(ui);
            });
        });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Normal end of the program: stop the session and save, if not done yet.
        self.shared.shutdown();
        log::event("exit");
    }
}

impl App {
    fn contents(&mut self, ui: &mut egui::Ui) {
        let (settings, busy, status, tick, devices, devices_loading, hotkey_errors) = {
            let c = self.shared.lock();
            (
                c.settings.clone(),
                c.busy,
                c.status.clone(),
                c.tick,
                c.devices.clone(),
                c.devices_loading,
                c.hotkey_errors.clone(),
            )
        };
        let running = status.is_some();

        // ---- on/off ----
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let mut on = settings.enabled;
            if toggle_switch(ui, &mut on).changed() {
                self.shared.set_enabled(on);
            }
            ui.label(RichText::new("DuoEar açık").size(22.0).strong());
        });
        if busy {
            ui.label(RichText::new(if settings.enabled { "Başlatılıyor..." } else { "Kapatılıyor..." }).weak());
        }
        ui.separator();

        // ---- status ----
        if let Some(st) = &status {
            status_row(ui, &model::status_line("Yutak", &st.sink));
            status_row(ui, &model::status_line("Kablolu", &st.a));
            status_row(ui, &model::status_line("İşitme cihazı", &st.b));
            if let Some(e) = &st.default_device_error {
                ui.colored_label(RED, format!("Windows ses çıkışı ayarlanamadı: {e}"));
            }
        } else if !busy {
            ui.horizontal(|ui| {
                dot(ui, GREY);
                ui.label("Kapalı. Windows sesi normal çalışıyor.");
            });
        }
        ui.separator();

        // ---- delay ----
        ui.heading("Gecikme");
        let mut offset = settings.offset_ms;
        ui.spacing_mut().slider_width = (ui.available_width() - 110.0).max(80.0);
        if ui
            .add(egui::Slider::new(&mut offset, model::OFFSET_MIN..=model::OFFSET_MAX).suffix(" ms"))
            .changed()
        {
            self.shared.set_offset(offset);
        }
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 3.0 * ui.spacing().item_spacing.x) / 4.0;
            for d in [-5, -1, 1, 5] {
                if ui.add_sized([width, 30.0], egui::Button::new(format!("{d:+}"))).clicked() {
                    self.shared.nudge(d);
                }
            }
        });
        ui.label(RichText::new("İki kulakta tek tık duyana kadar ayarla.").weak());
        ui.add_enabled_ui(running, |ui| {
            let label = if tick { "Test tıkı: açık" } else { "Test tıkı" };
            if ui.add_sized([ui.available_width(), 32.0], egui::Button::selectable(tick, label)).clicked() {
                self.shared.toggle_tick();
            }
        });
        ui.separator();

        // ---- volume ----
        ui.heading("Ses");
        for (idx, label) in ["Kablolu", "İşitme cihazı"].into_iter().enumerate() {
            ui.label(label);
            let mut v = settings.vol[idx];
            if ui.add(egui::Slider::new(&mut v, 0..=model::VOL_MAX).suffix(" %")).changed() {
                self.shared.set_vol(idx, v);
            }
        }
        let mut mono = settings.mono;
        let mut mode_changed = false;
        mode_changed |= ui.radio_value(&mut mono, true, "Mono (iki kulağa tüm ses)").changed();
        mode_changed |= ui
            .radio_value(&mut mono, false, "Stereo (sol kanal işitme cihazına, sağ kanal kulaklığa)")
            .changed();
        if mode_changed {
            self.shared.set_mono(mono);
        }
        ui.separator();

        // ---- devices ----
        let devices_header = egui::CollapsingHeader::new(RichText::new("Cihazlar").heading())
            .default_open(false)
            .show(ui, |ui| {
                if devices.is_none() {
                    self.shared.refresh_devices();
                }
                let list = devices.clone().unwrap_or_default();
                let mut src = settings.src.clone();
                let mut a = settings.a.clone();
                let mut b = settings.b.clone();
                let mut changed = false;
                changed |= device_combo(ui, "dev_sink", "Yutak (Windows sesinin gittiği çıkış)", &mut src, &list, false);
                changed |= device_combo(ui, "dev_wired", "Kablolu (kulaklık)", &mut a, &list, false);
                changed |= device_combo(ui, "dev_aid", "İşitme cihazı", &mut b, &list, true);
                if changed {
                    self.shared.set_devices(src, a, b);
                }
                ui.horizontal(|ui| {
                    if ui.add_enabled(!devices_loading, egui::Button::new("Yenile")).clicked() {
                        self.shared.refresh_devices();
                    }
                    if devices_loading {
                        ui.spinner();
                    }
                });
            });
        // Opening the section lists the devices afresh.
        if devices_header.header_response.clicked() && !devices_loading && devices.is_some() {
            self.shared.refresh_devices();
        }

        // ---- settings ----
        egui::CollapsingHeader::new(RichText::new("Ayarlar").heading()).default_open(false).show(ui, |ui| {
            let mut manage = settings.manage_default_device;
            if ui.checkbox(&mut manage, "Windows ses çıkışını otomatik yönet").changed() {
                self.shared.set_manage_default(manage);
            }
            if autostart::SUPPORTED {
                let mut on = self.autostart_on;
                if ui.checkbox(&mut on, "Windows ile birlikte başlat").changed() {
                    match autostart::set_enabled(on) {
                        Ok(()) => {
                            self.autostart_error = None;
                            log::event(&format!("autostart {}", if on { "on" } else { "off" }));
                        }
                        Err(e) => self.autostart_error = Some(e),
                    }
                    self.autostart_on = autostart::is_enabled();
                }
                if let Some(e) = &self.autostart_error {
                    ui.colored_label(RED, e);
                }
            }
            ui.add_space(4.0);
            ui.label(RichText::new("Kısayollar").strong());
            for line in hotkeys::help_lines() {
                ui.label(line);
            }
            for e in &hotkey_errors {
                ui.colored_label(AMBER, e);
            }
        });
    }
}

fn tone_color(tone: Tone) -> Color32 {
    match tone {
        Tone::Good => GREEN,
        Tone::Warn => AMBER,
        Tone::Bad => RED,
        Tone::Idle => GREY,
    }
}

/// A small filled circle in the text line.
fn dot(ui: &mut egui::Ui, color: Color32) {
    let size = ui.text_style_height(&egui::TextStyle::Body);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), size * 0.32, color);
}

fn status_row(ui: &mut egui::Ui, line: &StatusLine) {
    ui.horizontal(|ui| {
        dot(ui, tone_color(line.tone));
        ui.label(RichText::new(line.label).strong());
        ui.label(RichText::new(line.word).color(tone_color(line.tone)));
    });
    ui.horizontal(|ui| {
        ui.add_space(24.0);
        ui.label(RichText::new(&line.name).weak());
    });
    if let Some(d) = &line.detail {
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            ui.label(RichText::new(d).color(RED));
        });
    }
}

/// One output-device drop-down. Returns true when the choice changed; the
/// choice is stored as the device's full name. `allow_none` adds "(yok)".
fn device_combo(
    ui: &mut egui::Ui,
    id: &str,
    label: &str,
    needle: &mut String,
    devices: &[String],
    allow_none: bool,
) -> bool {
    let mut changed = false;
    ui.label(label);
    egui::ComboBox::from_id_salt(id)
        .width(ui.available_width() - 8.0)
        .selected_text(model::selected_device_text(needle, devices, allow_none.then_some("(yok)")))
        .show_ui(ui, |ui| {
            if allow_none && ui.selectable_label(needle.trim().is_empty(), "(yok)").clicked() {
                needle.clear();
                changed = true;
            }
            for name in devices {
                let selected = !needle.trim().is_empty() && duoear::session::name_matches(name, needle);
                if ui.selectable_label(selected, name).clicked() && !selected {
                    *needle = name.clone();
                    changed = true;
                }
            }
        });
    changed
}

/// A large on/off switch.
fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let height = 34.0;
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(height * 1.9, height), egui::Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, "DuoEar açık"));
    if ui.is_rect_visible(rect) {
        let radius = rect.height() / 2.0;
        let track = if *on { GREEN } else { Color32::from_gray(120) };
        ui.painter().rect_filled(rect, radius, track);
        let x = if *on { rect.right() - radius } else { rect.left() + radius };
        ui.painter().circle_filled(egui::pos2(x, rect.center().y), radius * 0.78, Color32::WHITE);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}
