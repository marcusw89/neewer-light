//! The window.
use std::{cell::Cell, collections::BTreeMap, path::PathBuf, sync::{Arc, Mutex, mpsc}, thread, time::{Duration, SystemTime}};

use eframe::egui::{self, Color32, Key, Sense, Stroke, vec2};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::{lights::{self, Action, Effects}, link::{Request, Status, run_link}, protocol::*, store::*};

pub const BG: Color32 = Color32::from_rgb(0x0f, 0x10, 0x14);

pub const CARD: Color32 = Color32::from_rgb(0x19, 0x1b, 0x21);

const CONTROL: Color32 = Color32::from_rgb(0x26, 0x29, 0x32);

pub const ACCENT: Color32 = Color32::from_rgb(0x5b, 0x8c, 0xff);

/// Text on top of the accent colour.
const ON_ACCENT: Color32 = Color32::from_rgb(0x0b, 0x10, 0x20);

fn theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG;
    visuals.extreme_bg_color = BG; // text boxes
    visuals.selection.bg_fill = ACCENT;
    visuals.selection.stroke.color = ON_ACCENT;
    visuals.slider_trailing_fill = true;
    visuals.handle_shape = egui::style::HandleShape::Circle;
    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_stroke.color = CONTROL; // separators
    for (widget, fill) in [(&mut widgets.inactive, CONTROL), (&mut widgets.hovered, Color32::from_rgb(0x32, 0x36, 0x42)), (&mut widgets.active, Color32::from_rgb(0x3c, 0x41, 0x50))] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.corner_radius = egui::CornerRadius::same(10);
    }
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals(visuals);
    ctx.all_styles_mut(|style| {
        style.spacing.button_padding = vec2(14.0, 7.0);
        style.spacing.item_spacing = vec2(8.0, 10.0);
        style.spacing.interact_size.y = 32.0;
        style.spacing.slider_rail_height = 8.0;
        for (kind, size) in [(egui::TextStyle::Heading, 20.0), (egui::TextStyle::Body, 14.0), (egui::TextStyle::Button, 14.0)] {
            style.text_styles.insert(kind, egui::FontId::proportional(size));
        }
    });
}

/// A rounded panel that takes the full width.
fn card(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().fill(CARD).corner_radius(16).inner_margin(16).show(ui, |ui| {
        ui.set_width(ui.available_width());
        content(ui);
    });
}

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

/// Tighter spacing, so a long list of chips leaves room for its sliders.
fn compact(ui: &mut egui::Ui) {
    let spacing = ui.spacing_mut();
    spacing.button_padding = vec2(10.0, 4.0);
    spacing.item_spacing = vec2(6.0, 6.0);
    spacing.interact_size.y = 28.0;
}

/// A pill that shows whether it is chosen.
fn chip<'a>(chosen: bool, text: &'a str) -> egui::Button<'a> {
    egui::Button::selectable(chosen, text).frame_when_inactive(true).corner_radius(16)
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
    egui::Button::new(egui::RichText::new(text).color(ON_ACCENT)).fill(ACCENT)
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
        theme(&ctx);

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
        let can = abilities(&self.devices);
        if (self.tab == Kind::Colour && !can.rgb) || (self.tab == Kind::Effect && !can.effects) {
            self.tab = Kind::White;
        }
        let tabs: Vec<_> = [(Kind::Colour, "Colour", can.rgb), (Kind::White, "White", true), (Kind::Effect, "Effects", can.effects)]
            .into_iter().filter(|t| t.2).collect();
        egui::Frame::new().fill(BG).corner_radius(12).inner_margin(4).show(ui, |ui| {
            ui.columns(tabs.len(), |columns| {
                for (column, (kind, title, _)) in columns.iter_mut().zip(&tabs) {
                    let tab = egui::Button::selectable(self.tab == *kind, *title).min_size(vec2(0.0, 32.0));
                    if column.vertical_centered_justified(|ui| ui.add(tab)).inner.clicked() {
                        self.tab = *kind;
                    }
                }
            });
        });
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
                ui.horizontal_wrapped(|ui| {
                    compact(ui);
                    for (index, title) in SCENES.iter().enumerate() {
                        let number = index as u16 + 1;
                        if ui.add(chip(self.scene[0] == number, title)).clicked() {
                            self.scene[0] = number;
                            changed = true;
                        }
                    }
                });
                changed |= slider(ui, "Brightness", &mut self.scene[1], 0, 100, |v| format!("{v}%"));
            }
            Kind::Effect => {
                ui.horizontal_wrapped(|ui| {
                    compact(ui);
                    for (index, (title, _)) in EFFECTS.iter().enumerate() {
                        let number = index as u16 + 1;
                        if ui.add(chip(self.effect == number, title)).clicked() {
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
                let size = ui.available_width().min(height - 300.0).clamp(180.0, 600.0);
                ui.vertical_centered(|ui| changed |= colour_wheel(ui, &mut self.colour, size));
                changed |= slider(ui, "Brightness", &mut self.colour[2], 0, 100, |v| format!("{v}%"));
            }
        }
        if changed {
            self.apply(self.tab);
        }
        ui.add_space(8.0);
        let kind = match self.tab { Kind::White => "white", Kind::Effect => "effect", _ => "colour" };
        ui.columns(2, |columns| {
            let size = vec2(0.0, 38.0);
            let label = format!("Use {kind}");
            if columns[0].vertical_centered_justified(|ui| ui.add(accent_button(&label).min_size(size))).inner.clicked() {
                self.apply(self.tab);
            }
            if columns[1].vertical_centered_justified(|ui| ui.add(egui::Button::new("Save as preset").min_size(size))).inner.clicked() {
                self.save();
            }
        });
    }

    /// A toggle for each light seen; commands go to the ticked ones.
    fn lights(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            let names: Vec<String> = self.devices.values().map(|d| lights::model_name(&d.0).to_owned()).collect();
            for ((address, (_, on)), name) in self.devices.iter_mut().zip(&names) {
                // two of one model are told apart by the end of their address
                let twin = names.iter().filter(|n| *n == name).count() > 1;
                let label = if twin { format!("{name} {}", &address[address.len().saturating_sub(5)..]) } else { name.clone() };
                if ui.add(chip(*on, &label)).clicked() {
                    *on = !*on;
                    changed = true;
                }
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
    }

    fn saved(&mut self, ui: &mut egui::Ui, scrolls: bool) {
        ui.heading("Presets");
        let label = ui.label(egui::RichText::new("Name (an existing one is replaced)").weak().size(12.0));
        let name = egui::TextEdit::singleline(&mut self.name).hint_text("Preset name").margin(vec2(10.0, 8.0));
        ui.add(name.desired_width(f32::INFINITY)).labelled_by(label.id);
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
                let row = egui::Button::selectable(self.selected.as_ref() == Some(label), label).right_text("");
                let row = ui.add(row.min_size(vec2(ui.available_width(), 34.0)));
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
        egui::Panel::top("header").frame(margin(BG)).show_separator_line(false).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Neewer Light");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Button::new("Off").min_size(vec2(64.0, 34.0))).clicked() {
                        self.power(false);
                    }
                    if ui.add(accent_button("On").min_size(vec2(64.0, 34.0))).clicked() {
                        self.power(true);
                    }
                });
            });
        });
        egui::Panel::bottom("status").frame(margin(BG)).show_separator_line(false).show(ui, |ui| {
            let status = self.status.get();
            // green when connected, amber while searching or after a problem
            let dot = if status.starts_with("Connected") { Color32::from_rgb(0x4a, 0xd2, 0x8a) } else { Color32::from_rgb(0xf0, 0xb4, 0x4c) };
            ui.horizontal_wrapped(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.0, dot);
                ui.weak(status);
            });
        });
        // presets sit beside the controls when there is room, otherwise below them
        let wide = ui.available_width() >= 520.0;
        let body = egui::Frame::new().fill(BG).inner_margin(egui::Margin { left: 12, right: 12, top: 0, bottom: 0 });
        if wide {
            egui::Panel::right("presets").exact_size(230.0).resizable(false).show_separator_line(false)
                .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin { left: 0, right: 12, top: 0, bottom: 0 }))
                .show(ui, |ui| card(ui, |ui| self.saved(ui, true)));
        }
        egui::CentralPanel::default().frame(body).show(ui, |ui| {
            let height = ui.available_height();
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                card(ui, |ui| self.lights(ui));
                card(ui, |ui| self.tabs(ui, height));
                if !wide {
                    card(ui, |ui| self.saved(ui, false));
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
        .with_inner_size([620.0, 780.0])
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
