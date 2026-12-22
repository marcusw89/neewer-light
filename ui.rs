//! The window.
use std::{cell::Cell, collections::BTreeMap, path::PathBuf, sync::{Arc, Mutex, mpsc}, thread, time::{Duration, SystemTime}};

use eframe::egui::{self, Color32, Key, Sense, Stroke, vec2};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::{lights::{self, Action, Effects}, link::{Request, Status, run_link}, protocol::*, store::*, style::*};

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

/// The icon beside each effect and each older scene.
const EFFECT_ICONS: [&str; 17] = [
    icon::LIGHTNING, icon::CAMERA, icon::LIGHTBULB, icon::BOMB, icon::WRENCH, icon::SUN, icon::RAINBOW, icon::HEARTBEAT,
    icon::HEART, icon::POLICE_CAR, icon::FLAME, icon::ARROWS_CLOCKWISE, icon::REPEAT, icon::ARROWS_LEFT_RIGHT,
    icon::TELEVISION_SIMPLE, icon::SPARKLE, icon::CONFETTI,
];
const SCENE_ICONS: [&str; 9] = [
    icon::POLICE_CAR, icon::AMBULANCE, icon::FIRE_TRUCK, icon::SPARKLE, icon::CONFETTI, icon::FLAME, icon::CAMERA,
    icon::TELEVISION_SIMPLE, icon::LIGHTNING,
];

/// Track colours from no light to full light.
fn brightness_track() -> Track {
    Track::Fade(vec![Color32::from_gray(0x60), Color32::WHITE])
}

/// The colours that suit a slider of an effect.
fn track(key: &str) -> Track {
    match key {
        "temp" | "temp2" => Track::Fade(vec![Color32::from_rgb(0xff, 0xb4, 0x6b), Color32::WHITE, Color32::from_rgb(0x86, 0xdc, 0xf5)]),
        "hue" | "hue2" => Track::Fade((0..=6).map(|i| to_colour(i * 60 % 360, 100)).collect()),
        "bri" | "low" => brightness_track(),
        _ => Track::Blocks,
    }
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
    /// the presets page is open
    browsing: bool,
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
            browsing: false,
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
    fn tabs(&mut self, ui: &mut egui::Ui) {
        let can = abilities(&self.devices);
                let mut changed = false;
        match self.tab {
            Kind::White => {
                let [bri, kelvin] = &mut self.white;
                let mut hundreds = *kelvin / 100;
                card(ui, |ui| {
                    if slider(ui, "CCT", &mut hundreds, can.coolest, can.warmest, track("temp"), |v| format!("{v}00K")) {
                        *kelvin = hundreds * 100;
                        changed = true;
                    }
                });
                card(ui, |ui| changed |= slider(ui, "Brightness", bri, 0, 100, brightness_track(), |v| format!("{v}%")));
            }
            Kind::Effect if can.scenes => {
                card(ui, |ui| changed |= slider(ui, "Brightness", &mut self.scene[1], 0, 100, brightness_track(), |v| format!("{v}%")));
            }
            Kind::Effect => {
                for key in controls(self.effect) {
                    let &(_, title, low, high, _) = CONTROLS.iter().find(|c| c.0 == key).unwrap();
                    let value = self.fx.get_mut(key).unwrap();
                    card(ui, |ui| {
                        changed |= slider(ui, title, value, low, high, track(key), |v| match key {
                            "low" | "bri" | "sat" => format!("{v}%"),
                            "temp" | "temp2" => format!("{v}00K"),
                            "hue" | "hue2" => format!("{v}\u{b0}"),
                            "car" => CAR[v as usize].into(),
                            "mix" => MIX[v as usize].into(),
                            _ => v.to_string(),
                        });
                    });
                }
            }
            _ => {
                card(ui, |ui| {
                    let size = ui.available_width().min(240.0);
                    ui.vertical_centered(|ui| changed |= colour_wheel(ui, &mut self.colour, size));
                });
                card(ui, |ui| changed |= slider(ui, "Brightness", &mut self.colour[2], 0, 100, brightness_track(), |v| format!("{v}%")));
            }
        }
        if changed {
            self.apply(self.tab);
        }
        let kind = match self.tab { Kind::White => "CCT", Kind::Effect => "scene", _ => "HSI" };
        ui.vertical_centered_justified(|ui| {
            if ui.add(egui::Button::new(format!("Use {kind}")).fill(ACCENT).min_size(vec2(0.0, 38.0))).clicked() {
                self.apply(self.tab);
            }
        });
    }

    /// Pick a scene. Returns after sending it.
    fn scenes(&mut self, ui: &mut egui::Ui) {
        let can = abilities(&self.devices);
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            if can.scenes {
                for (index, (title, icon)) in SCENES.iter().zip(SCENE_ICONS).enumerate() {
                    let number = index as u16 + 1;
                    if tile(ui, icon, title, self.scene[0] == number) {
                        self.scene[0] = number;
                        changed = true;
                    }
                }
            } else {
                for (index, ((title, _), icon)) in EFFECTS.iter().zip(EFFECT_ICONS).enumerate() {
                    let number = index as u16 + 1;
                    if tile(ui, icon, title, self.effect == number) {
                        self.effect = number;
                        changed = true;
                    }
                }
            }
        });
        if changed {
            self.apply(Kind::Effect);
        }
    }

    /// Choose a preset from a list, or save what the page shows as a new one.
    fn quick_presets(&mut self, ui: &mut egui::Ui) {
        ui.label("Preset");
        let mut wanted = None;
        egui::ComboBox::from_id_salt("preset").width(ui.available_width()).selected_text(self.selected.as_deref().unwrap_or("Choose a preset"))
            .show_ui(ui, |ui| {
                for label in self.presets.keys() {
                    if ui.selectable_label(self.selected.as_ref() == Some(label), label).clicked() {
                        wanted = Some(label.clone());
                    }
                }
            });
        if let Some(label) = wanted {
            self.use_preset(&label);
            self.name = label.clone();
            self.selected = Some(label);
        }
        ui.horizontal(|ui| {
            let width = ui.available_width() - 70.0;
            ui.add(egui::TextEdit::singleline(&mut self.name).hint_text("Preset name").desired_width(width).margin(vec2(8.0, 7.0)));
            if ui.button("Save").clicked() {
                self.save();
            }
        });
    }

    /// The colour the settings on screen should give.
    fn preview(&self, ui: &mut egui::Ui) {
        let dim = |colour: Color32, bri: u16| Color32::BLACK.lerp_to_gamma(colour, 0.2 + 0.8 * f32::from(bri) / 100.0);
        let (colour, text) = match self.tab {
            Kind::White => {
                let [bri, kelvin] = self.white;
                let (warm, cool) = (Color32::from_rgb(0xff, 0xb4, 0x6b), Color32::from_rgb(0xc4, 0xe4, 0xff));
                let at = (f32::from(kelvin) - 2500.0) / 7500.0;
                (dim(warm.lerp_to_gamma(cool, (at * 1.6).clamp(0.0, 1.0)), bri), format!("{bri}%  ·  {kelvin}K"))
            }
            _ => {
                let [hue, sat, bri] = self.colour;
                (dim(to_colour(hue, sat), bri), format!("{bri}%  ·  {hue}\u{b0}  ·  {sat}%"))
            }
        };
        ui.vertical_centered(|ui| {
            let side = ui.available_width().min(320.0);
            ui.add_space(24.0);
            let rect = ui.allocate_exact_size(vec2(side, side), Sense::hover()).0;
            ui.painter().rect_filled(rect, 16.0, colour);
            ui.add_space(8.0);
            ui.weak(text);
        });
    }

    /// A toggle for each light seen; commands go to the ticked ones.
    fn lights(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        {
            let names: Vec<String> = self.devices.values().map(|d| lights::model_name(&d.0).to_owned()).collect();
            for ((address, (_, on)), name) in self.devices.iter_mut().zip(&names) {
                // two of one model are told apart by the end of their address
                let twin = names.iter().filter(|n| *n == name).count() > 1;
                let label = if twin { format!("{name} {}", &address[address.len().saturating_sub(5)..]) } else { name.clone() };
                if ui.add(egui::Button::selectable(*on, label).frame_when_inactive(true)).clicked() {
                    *on = !*on;
                    changed = true;
                }
            }
            if round(ui, icon::MAGNIFYING_GLASS, 32.0, false).on_hover_text("Find lights").clicked() {
                if let Some(commands) = &self.commands {
                    let _ = commands.send(Request::Sync);
                }
            }
        }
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
        let label = ui.label(egui::RichText::new("Name (an existing one is replaced)").weak().size(12.0));
        let name = egui::TextEdit::singleline(&mut self.name).hint_text("Preset name").margin(vec2(10.0, 8.0));
        ui.add(name.desired_width(f32::INFINITY)).labelled_by(label.id);
        let mut wanted = None;
        ui.horizontal(|ui| {
            // saves what the last open tab shows
            if ui.button("Save").clicked() {
                self.save();
            }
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
                let chosen = self.selected.as_ref() == Some(label);
                let bulb = egui::RichText::new(icon::LIGHTBULB).family(icons()).size(18.0);
                let row = egui::Button::selectable(chosen, (bulb, label.as_str())).frame_when_inactive(true).right_text("");
                let row = if chosen { row } else { row.fill(PANEL) };
                let row = ui.add(row.min_size(vec2(ui.available_width(), 48.0)));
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

        let frame = |fill| egui::Frame::new().fill(fill).inner_margin(12);
        let can = abilities(&self.devices);
        if (self.tab == Kind::Colour && !can.rgb) || (self.tab == Kind::Effect && !can.effects) {
            self.tab = Kind::White;
        }
        egui::Panel::left("rail").exact_size(84.0).resizable(false).show_separator_line(false)
            .frame(egui::Frame::new().fill(PANEL)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let pages = [(Kind::White, icon::THERMOMETER_SIMPLE, "CCT", true), (Kind::Colour, icon::PALETTE, "HSI", can.rgb), (Kind::Effect, icon::FILM_SLATE, "Scene", can.effects)];
                for (kind, icon, name, shown) in pages {
                    if shown && rail_item(ui, icon, name, !self.browsing && self.tab == kind) {
                        self.tab = kind;
                        self.browsing = false;
                    }
                }
                if rail_item(ui, icon::BOOKMARK_SIMPLE, "Presets", self.browsing) {
                    self.browsing = true;
                }
            });
        egui::Panel::top("header").frame(frame(BG)).show_separator_line(false).show(ui, |ui| {
            let names: Vec<&str> = self.devices.values().filter(|d| d.1).map(|d| lights::model_name(&d.0)).collect();
            ui.heading(if names.is_empty() { "Neewer Light".into() } else { names.join(" · ") });
            ui.horizontal_wrapped(|ui| {
                // what this PC last did; the light's own button is not seen
                let on = is_on();
                if switch(ui, on) {
                    self.power(!on);
                }
                ui.label(if on { "On" } else { "Off" });
                ui.separator();
                self.lights(ui);
            });
        });
        egui::Panel::bottom("status").frame(frame(BG)).show_separator_line(false).show(ui, |ui| {
            let status = self.status.get();
            // green when connected, amber while searching or after a problem
            let dot = if status.starts_with("Connected") { Color32::from_rgb(0x4a, 0xd2, 0x8a) } else { Color32::from_rgb(0xf0, 0xb4, 0x4c) };
            ui.horizontal_wrapped(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.0, dot);
                ui.weak(egui::RichText::new(status).size(12.0));
            });
        });
        // a column of control cards beside the preview or the scenes, when there is room
        let wide = ui.available_width() >= 640.0;
        if wide && !self.browsing {
            egui::Panel::left("controls").exact_size(340.0).resizable(false).show_separator_line(false).frame(frame(BG)).show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    card(ui, |ui| self.quick_presets(ui));
                    self.tabs(ui);
                });
            });
        }
        egui::CentralPanel::default().frame(frame(BG)).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                if self.browsing {
                    card(ui, |ui| self.saved(ui, false));
                    return;
                }
                if self.tab == Kind::Effect {
                    card(ui, |ui| self.scenes(ui));
                } else if wide {
                    self.preview(ui);
                }
                if !wide {
                    self.tabs(ui);
                    card(ui, |ui| self.quick_presets(ui));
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
        .with_inner_size([960.0, 720.0])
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
