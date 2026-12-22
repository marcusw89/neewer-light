//! The window.
use std::{cell::Cell, collections::BTreeMap, path::PathBuf, sync::{Arc, Mutex, mpsc}, thread, time::{Duration, SystemTime}};

use eframe::egui::{self, Color32, Key, Sense, Stroke, vec2};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::{lights::{self, Action, Effects}, link::{Request, Status, run_link}, protocol::*, store::*};

pub const BG: Color32 = Color32::from_rgb(0x16, 0x17, 0x1b);

pub const CARD: Color32 = Color32::from_rgb(0x22, 0x24, 0x2a);

pub const ACCENT: Color32 = Color32::from_rgb(0x5b, 0x8c, 0xff);

/// Point relative to the wheel centre -> (hue, saturation).
pub fn wheel_pick(dx: f32, dy: f32, radius: f32) -> (u16, u16) {
    let hue = (-dy).atan2(dx).to_degrees().round().rem_euclid(360.0) as u16;
    (hue, (dx.hypot(dy) / radius * 100.0).round().min(100.0) as u16)
}

pub fn wheel_point(hue: u16, sat: u16, radius: f32) -> egui::Vec2 {
    let angle = f32::from(hue).to_radians();
    vec2(angle.cos(), -angle.sin()) * radius * f32::from(sat) / 100.0
}

pub fn to_colour(hue: u16, sat: u16) -> Color32 {
    let channel = |offset: f32| {
        let k = (offset + f32::from(hue) / 60.0) % 6.0;
        ((1.0 - f32::from(sat) / 100.0 * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u8
    };
    Color32::from_rgb(channel(5.0), channel(3.0), channel(1.0))
}

/// Angle is hue, distance from the centre is saturation. Click, drag or use the arrow keys.
pub fn colour_wheel(ui: &mut egui::Ui, [hue, sat, _]: &mut [u16; 3], size: f32) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click_and_drag());
    let (centre, radius) = (rect.center(), rect.width() / 2.0 - 10.0);
    let before = (*hue, *sat);

    if response.clicked() || response.drag_started() {
        response.request_focus();
    }
    if let Some(point) = response.interact_pointer_pos() {
        (*hue, *sat) = wheel_pick(point.x - centre.x, point.y - centre.y, radius);
    }
    if response.has_focus() {
        let arrows = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
        ui.memory_mut(|m| m.set_focus_lock_filter(response.id, arrows));
        ui.input(|input| {
            if input.key_pressed(Key::ArrowLeft) { *hue = (*hue + 5) % 360 }
            if input.key_pressed(Key::ArrowRight) { *hue = (*hue + 355) % 360 }
            if input.key_pressed(Key::ArrowUp) { *sat = (*sat + 5).min(100) }
            if input.key_pressed(Key::ArrowDown) { *sat = sat.saturating_sub(5) }
        });
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::ColorWell, true, format!("Colour wheel: hue {hue}, saturation {sat}"))
    });

    // A fan from white in the middle: colour is linear in saturation, and in hue between degrees.
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(centre, Color32::WHITE);
    for degree in 0..360 {
        mesh.colored_vertex(centre + wheel_point(degree, 100, radius), to_colour(degree, 100));
        mesh.add_triangle(0, u32::from(degree) + 1, (u32::from(degree) + 1) % 360 + 1);
    }
    ui.painter().add(mesh);
    if response.has_focus() {
        ui.painter().circle_stroke(centre, radius + 5.0, Stroke::new(2.0, ACCENT));
    }
    let marker = centre + wheel_point(*hue, *sat, radius);
    ui.painter().circle(marker, 9.0, to_colour(*hue, *sat), Stroke::new(3.0, Color32::WHITE));
    before != (*hue, *sat)
}

/// Labelled slider; `shown` is the formatted value.
pub fn slider(ui: &mut egui::Ui, title: &str, value: &mut u16, low: u16, high: u16, shown: impl Fn(u16) -> String) -> bool {
    ui.add_space(6.0);
    let label = ui.horizontal(|ui| {
        let label = ui.label(title);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(shown(*value)));
        label
    });
    ui.spacing_mut().slider_width = ui.available_width();
    ui.add(egui::Slider::new(value, low..=high).show_value(false)).labelled_by(label.inner.id).changed()
}

pub fn accent_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(text).color(Color32::from_rgb(0x0b, 0x10, 0x20))).fill(ACCENT)
}

pub struct App {
    commands: Option<UnboundedSender<Request>>,
    status: Status,
    tab: Kind,
    colour: [u16; 3],
    white: [u16; 2], // brightness, kelvin
    effect: u16,
    fx: BTreeMap<&'static str, u16>,
    path: PathBuf,
    presets: Presets,
    broken: Option<String>,
    name: String,
    selected: Option<String>,
    /// Preset whose Delete button has been pressed once.
    deleting: Option<String>,
    /// Sent to the light but not yet written to the last-settings file.
    unsaved: Cell<Option<Kind>>,
    /// When that file last changed, to notice command line changes.
    seen: Option<SystemTime>,
    devices: Devices,
    devices_seen: Option<SystemTime>,
    /// scene number and brightness, for lights with fixed scenes
    scene: [u16; 2],
}

/// What the ticked lights can do between them.
#[derive(Debug, PartialEq)]
struct Abilities {
    rgb: bool,
    coolest: u16,
    warmest: u16,
    effects: bool,
    /// only the fixed scenes of older lights
    scenes: bool,
}

/// With no light known yet, everything the GL1C does.
fn abilities(devices: &Devices) -> Abilities {
    let models: Vec<_> = devices.values().filter(|d| d.1).map(|d| lights::model(&d.0)).collect();
    if models.is_empty() {
        return Abilities { rgb: true, coolest: 29, warmest: 70, effects: true, scenes: false };
    }
    let full = models.iter().any(|m| matches!(m.effects, Effects::Sub | Effects::Mac));
    let scenes = !full && models.iter().any(|m| m.effects == Effects::Nine);
    Abilities {
        rgb: models.iter().any(|m| m.rgb),
        coolest: models.iter().map(|m| m.coolest).min().unwrap_or(29),
        warmest: models.iter().map(|m| m.warmest).max().unwrap_or(70),
        effects: full || scenes,
        scenes,
    }
}

impl App {
    /// `done` is signalled once the light has been disconnected.
    fn new(ctx: egui::Context, done: mpsc::Sender<()>) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = BG;
        visuals.selection.bg_fill = ACCENT;
        visuals.selection.stroke.color = Color32::from_rgb(0x0b, 0x10, 0x20);
        visuals.slider_trailing_fill = true;
        ctx.set_theme(egui::Theme::Dark);
        ctx.set_visuals(visuals);
        ctx.all_styles_mut(|style| style.spacing.button_padding = vec2(14.0, 6.0));

        let status = Status(Arc::new(Mutex::new("Starting...".into())), ctx);
        let (commands, receiver) = unbounded_channel();
        let worker_status = status.clone();
        thread::spawn(move || {
            match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(runtime) => runtime.block_on(async {
                    for light in run_link(receiver, worker_status).await.0 {
                        light.close().await; // closing anyway
                    }
                }),
                Err(error) => worker_status.set(format!("Bluetooth is off: {error}")),
            }
            let _ = done.send(());
        });

        let path = presets_path();
        let (presets, broken) = match load_presets(&path) {
            Ok(presets) => (presets, None),
            Err(error) => (Presets::new(), Some(format!("Presets are off, could not read {}: {error}", path.display()))),
        };
        if let Some(message) = &broken {
            status.set(message.clone());
        }
        let mut app = App {
            commands: Some(commands),
            status,
            tab: Kind::Colour,
            colour: [0, 100, 30],
            white: [30, 5600],
            effect: 1,
            fx: CONTROLS.iter().map(|c| (c.0, c.4)).collect(),
            path,
            presets,
            broken,
            name: String::new(),
            selected: None,
            deleting: None,
            unsaved: Cell::new(None),
            seen: None,
            devices: load_devices(),
            devices_seen: modified(&devices_path()),
            scene: [1, 30],
        };
        app.reload();
        app
    }

    /// Show what was last used; nothing is sent to the light.
    fn reload(&mut self) {
        let path = last_path();
        self.seen = modified(&path);
        if let Ok(last) = load_presets(&path) {
            for key in ["colour", "white", "effect", "scene", "last"] {
                if let Some((mode, values)) = last.get(key) {
                    self.show(mode, values);
                }
            }
        }
    }

    fn save_last(&mut self) {
        let Some(sent) = self.unsaved.take() else { return };
        let mut last: Presets = [(Kind::Colour, false), (Kind::White, false), (Kind::Effect, false), (Kind::Effect, true)]
            .map(|(kind, scenes)| self.settings(kind, scenes))
            .into_iter()
            .map(|entry| (entry.0.clone(), entry))
            .collect();
        last.insert("last".into(), self.settings(sent, abilities(&self.devices).scenes));
        let path = last_path();
        if let Err(error) = save_presets(&last, &path) {
            self.status.set(format!("Could not save the last settings: {error}"));
        }
        self.seen = modified(&path);
    }

    fn send(&self, action: Action) {
        let kind = match action {
            Action::Power(_) => None,
            Action::Colour(_) => Some(Kind::Colour),
            Action::White(_) => Some(Kind::White),
            Action::Effect(_) | Action::Scene(_) => Some(Kind::Effect),
        };
        if let Some(commands) = &self.commands {
            let _ = commands.send(Request::Send(action));
        }
        if kind.is_some() {
            self.unsaved.set(kind);
        }
    }

    fn power(&self, on: bool) {
        self.send(Action::Power(on));
        if let Err(error) = save_power(on) {
            self.status.set(format!("Could not save the power state: {error}"));
        }
    }

    /// Send what the given tab currently shows.
    fn apply(&self, kind: Kind) {
        if kind != Kind::Power {
            let (mode, values) = self.settings(kind, abilities(&self.devices).scenes);
            self.send(Action::from_entry(&mode, &values));
        }
    }

    /// A tab's settings in preset form.
    fn settings(&self, kind: Kind, scenes: bool) -> (String, Vec<u16>) {
        let (mode, values) = match kind {
            Kind::White => ("white", self.white.to_vec()),
            Kind::Effect if scenes => ("scene", self.scene.to_vec()),
            Kind::Effect => {
                let values = [self.effect].into_iter().chain(controls(self.effect).map(|key| self.fx[key]));
                ("effect", values.collect())
            }
            _ => ("colour", self.colour.to_vec()),
        };
        (mode.into(), values)
    }

    /// Put preset values on their tab and switch to it.
    fn show(&mut self, mode: &str, values: &[u16]) {
        self.tab = match mode {
            "colour" => {
                self.colour = [values[0], values[1], values[2]];
                Kind::Colour
            }
            "white" => {
                self.white = [values[0], values[1]];
                Kind::White
            }
            "scene" => {
                self.scene = [values[0], values[1]];
                Kind::Effect
            }
            _ => {
                self.effect = values[0];
                self.fx.extend(controls(values[0]).zip(values[1..].iter().copied()));
                Kind::Effect
            }
        };
    }

    fn use_preset(&mut self, label: &str) {
        let Some((mode, values)) = self.presets.get(label).cloned() else { return };
        self.show(&mode, &values);
        // the preset's own values, even where the ticked lights would show another list
        self.send(Action::from_entry(&mode, &values));
    }

    fn store(&mut self, changed: Presets) {
        if let Some(message) = &self.broken {
            return self.status.set(message.clone());
        }
        match save_presets(&changed, &self.path) {
            Ok(()) => self.presets = changed,
            Err(error) => self.status.set(format!("Could not save presets: {error}")),
        }
    }

    fn save(&mut self) {
        let label = self.name.trim().to_owned();
        if label.is_empty() {
            return self.status.set("Type a preset name first");
        }
        let mut changed = self.presets.clone();
        changed.insert(label, self.settings(self.tab, abilities(&self.devices).scenes));
        self.store(changed);
    }

    /// `height` is what the window can show, to size the wheel and the effect list.
    fn tabs(&mut self, ui: &mut egui::Ui, height: f32) {
        self.lights(ui);
        let can = abilities(&self.devices);
        if (self.tab == Kind::Colour && !can.rgb) || (self.tab == Kind::Effect && !can.effects) {
            self.tab = Kind::White;
        }
        ui.horizontal(|ui| {
            for (kind, title, shown) in [(Kind::Colour, "Colour", can.rgb), (Kind::White, "White", true), (Kind::Effect, "Effects", can.effects)] {
                if shown {
                    ui.selectable_value(&mut self.tab, kind, title);
                }
            }
        });
        ui.separator();
        let mut changed = false;
        match self.tab {
            Kind::White => {
                let [bri, kelvin] = &mut self.white;
                changed |= slider(ui, "Brightness", bri, 0, 100, |v| format!("{v}%"));
                let mut hundreds = *kelvin / 100;
                if slider(ui, "Temperature", &mut hundreds, can.coolest, can.warmest, |v| format!("{v}00 K")) {
                    *kelvin = hundreds * 100;
                    changed = true;
                }
            }
            Kind::Effect if can.scenes => {
                for (index, title) in SCENES.iter().enumerate() {
                    let number = index as u16 + 1;
                    if ui.selectable_label(self.scene[0] == number, *title).clicked() {
                        self.scene[0] = number;
                        changed = true;
                    }
                }
                changed |= slider(ui, "Brightness", &mut self.scene[1], 0, 100, |v| format!("{v}%"));
            }
            Kind::Effect => {
                egui::ScrollArea::vertical().max_height((height * 0.25).max(132.0)).auto_shrink([false, true]).show(ui, |ui| {
                    for (index, (title, _)) in EFFECTS.iter().enumerate() {
                        let number = index as u16 + 1;
                        if ui.selectable_label(self.effect == number, *title).clicked() {
                            self.effect = number;
                            changed = true;
                        }
                    }
                });
                for key in controls(self.effect) {
                    let &(_, title, low, high, _) = CONTROLS.iter().find(|c| c.0 == key).unwrap();
                    let value = self.fx.get_mut(key).unwrap();
                    changed |= slider(ui, title, value, low, high, |v| match key {
                        "low" | "bri" | "sat" => format!("{v}%"),
                        "temp" | "temp2" => format!("{v}00 K"),
                        "hue" | "hue2" => format!("{v}\u{b0}"),
                        "car" => CAR[v as usize].into(),
                        "mix" => MIX[v as usize].into(),
                        _ => v.to_string(),
                    });
                }
            }
            _ => {
                // leaves room under the wheel for the slider and buttons
                let size = ui.available_width().min(height - 170.0).clamp(180.0, 600.0);
                ui.vertical_centered(|ui| changed |= colour_wheel(ui, &mut self.colour, size));
                changed |= slider(ui, "Brightness", &mut self.colour[2], 0, 100, |v| format!("{v}%"));
            }
        }
        if changed {
            self.apply(self.tab);
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let kind = match self.tab { Kind::White => "white", Kind::Effect => "effect", _ => "colour" };
            if ui.add(accent_button(&format!("Use {kind}"))).clicked() {
                self.apply(self.tab);
            }
            if ui.button("Save as preset").clicked() {
                self.save();
            }
        });
    }

    /// A tick box for each light seen; commands go to the ticked ones.
    fn lights(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            let names: Vec<String> = self.devices.values().map(|d| lights::model_name(&d.0).to_owned()).collect();
            for ((address, (_, on)), name) in self.devices.iter_mut().zip(&names) {
                // two of one model are told apart by the end of their address
                let twin = names.iter().filter(|n| *n == name).count() > 1;
                let label = if twin { format!("{name} {}", &address[address.len().saturating_sub(5)..]) } else { name.clone() };
                changed |= ui.checkbox(on, label).changed();
            }
            if ui.button("Find lights").clicked() {
                if let Some(commands) = &self.commands {
                    let _ = commands.send(Request::Sync);
                }
            }
        });
        if changed {
            if let Err(error) = save_devices(&self.devices) {
                self.status.set(format!("Could not save the list of lights: {error}"));
            }
            self.devices_seen = modified(&devices_path());
            if let Some(commands) = &self.commands {
                let _ = commands.send(Request::Sync);
            }
        }
        ui.separator();
    }

    fn saved(&mut self, ui: &mut egui::Ui, scrolls: bool) {
        ui.heading("Presets");
        let label = ui.label("Name (an existing one is replaced)");
        ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(f32::INFINITY)).labelled_by(label.id);
        let mut wanted = None;
        ui.horizontal(|ui| {
            if ui.button("Apply").clicked() {
                wanted = self.selected.clone();
            }
            let confirming = self.selected.is_some() && self.deleting == self.selected;
            if ui.button(if confirming { "Confirm delete" } else { "Delete" }).clicked() {
                if !confirming {
                    self.deleting = self.selected.clone();
                } else if let Some(label) = self.selected.take() {
                    self.deleting = None;
                    let mut changed = self.presets.clone();
                    changed.remove(&label);
                    self.store(changed);
                }
            }
        });
        ui.separator();
        // below the controls the whole page scrolls instead
        egui::ScrollArea::new([false, scrolls]).auto_shrink([false, !scrolls]).show(ui, |ui| {
            for label in self.presets.keys() {
                let row = ui.selectable_label(self.selected.as_ref() == Some(label), label);
                if row.clicked() {
                    self.selected = Some(label.clone());
                    self.deleting = None;
                    self.name = label.clone();
                }
                // double-click, or Enter on the focused row
                if row.double_clicked() || (row.has_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                    wanted = Some(label.clone());
                }
            }
        });
        if let Some(label) = wanted {
            self.use_preset(&label);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        // written once the mouse is let go, not on every step of a drag
        if self.unsaved.get().is_some() {
            if !ui.input(|i| i.pointer.any_down()) {
                self.save_last();
            }
        } else if modified(&last_path()) != self.seen {
            self.reload();
        }
        if modified(&devices_path()) != self.devices_seen {
            self.devices_seen = modified(&devices_path());
            self.devices = load_devices();
        }
        ui.ctx().request_repaint_after(Duration::from_secs(1));

        let margin = |fill| egui::Frame::new().fill(fill).inner_margin(12);
        egui::Panel::top("header").frame(margin(BG)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Neewer Light");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Off").clicked() {
                        self.power(false);
                    }
                    if ui.add(accent_button("On")).clicked() {
                        self.power(true);
                    }
                });
            });
        });
        egui::Panel::bottom("status").frame(margin(BG)).show(ui, |ui| {
            ui.weak(self.status.get());
        });
        // presets sit beside the controls when there is room, otherwise below them
        let wide = ui.available_width() >= 520.0;
        if wide {
            egui::Panel::right("presets").exact_size(230.0).resizable(false).frame(margin(BG)).show(ui, |ui| self.saved(ui, true));
        }
        egui::CentralPanel::default().frame(margin(CARD)).show(ui, |ui| {
            let height = ui.available_height();
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                self.tabs(ui, height);
                if !wide {
                    ui.separator();
                    self.saved(ui, false);
                }
            });
        });
    }

    fn on_exit(&mut self) {
        self.save_last();
        self.commands = None; // tells the worker to disconnect
    }
}

pub fn open_window() -> eframe::Result {
    let viewport = egui::ViewportBuilder::default()
        .with_app_id("neewer-light")
        .with_title("Neewer Light")
        .with_inner_size([540.0, 720.0])
        .with_min_inner_size([360.0, 420.0]);
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    let (done, closed) = mpsc::channel();
    let result = eframe::run_native("neewer-light", options, Box::new(|cc| Ok(Box::new(App::new(cc.egui_ctx.clone(), done)))));
    // the window is gone by now, so disconnecting does not hold it open
    let _ = closed.recv_timeout(Duration::from_secs(5));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_follow_the_ticked_lights() {
        let devices = |list: &[(&str, bool)]| -> Devices { list.iter().enumerate().map(|(i, d)| (i.to_string(), (d.0.to_string(), d.1))).collect() };
        assert_eq!(abilities(&Devices::new()), abilities(&devices(&[("NEEWER-GL1C", true)])));
        let white_only = abilities(&devices(&[("NEEWER-SNL530", true), ("NEEWER-GL1C", false)]));
        assert_eq!(white_only, Abilities { rgb: false, coolest: 32, warmest: 56, effects: false, scenes: false });
        assert!(abilities(&devices(&[("NEEWER-RGB660 PRO", true)])).scenes);
        assert!(!abilities(&devices(&[("NEEWER-RGB660 PRO", true), ("NEEWER-GL1C", true)])).scenes);
    }

    #[test]
    fn wheel() {
        assert_eq!(wheel_pick(100.0, 0.0, 100.0), (0, 100));
        assert_eq!(wheel_pick(0.0, -50.0, 100.0), (90, 50));
        assert_eq!(wheel_pick(0.0, 500.0, 100.0), (270, 100)); // dragging outside the wheel
        let point = wheel_point(210, 80, 120.0);
        assert_eq!(wheel_pick(point.x, point.y, 120.0), (210, 80));
        assert_eq!(to_colour(0, 100), Color32::from_rgb(255, 0, 0));
        assert_eq!(to_colour(120, 50), Color32::from_rgb(128, 255, 128));
    }
}
