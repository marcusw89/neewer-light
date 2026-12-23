//! Everything the window does, without drawing it: the front end shows a `View` and reports input.
use std::{collections::BTreeMap, path::PathBuf, sync::mpsc, thread, time::{Duration, SystemTime}};

use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::{lights::{self, Action, Effects}, link::{Request, Status, run_link}, protocol::*, store::*};

pub type Rgb = [u8; 3];

/// Codepoints in fonts/Phosphor.ttf.
pub mod icon {
    pub const THERMOMETER: &str = "\u{E5CC}";
    pub const PALETTE: &str = "\u{E6C8}";
    pub const SLATE: &str = "\u{E8C2}";
    pub const BOOKMARK: &str = "\u{E0EA}";
    pub const SEARCH: &str = "\u{E30C}";
    pub const BULB: &str = "\u{E2DC}";
}

/// The icon beside each effect and each older scene.
const EFFECT_ICONS: [&str; 17] = ["\u{E2DE}", "\u{E10E}", "\u{E2DC}", "\u{EE0A}", "\u{E5D4}", "\u{E472}", "\u{E598}", "\u{E2AC}", "\u{E2A8}", "\u{EC4A}", "\u{E624}", "\u{E094}", "\u{E3F6}", "\u{E0A0}", "\u{EAE6}", "\u{E6A2}", "\u{E81A}"];
const SCENE_ICONS: [&str; 9] = ["\u{EC4A}", "\u{E572}", "\u{E574}", "\u{E6A2}", "\u{E81A}", "\u{E624}", "\u{E10E}", "\u{EAE6}", "\u{E2DE}"];

const WARM: Rgb = [0xff, 0xb4, 0x6b];
const COOL: Rgb = [0x86, 0xdc, 0xf5];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page { Cct, Hsi, Scene, Presets }

#[derive(Clone, PartialEq, Debug)]
pub struct Slider {
    pub key: &'static str,
    pub title: &'static str,
    pub value: u16,
    pub low: u16,
    pub high: u16,
    pub text: String,
    /// colours from end to end; empty for a row of blocks
    pub track: Vec<Rgb>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Tile { pub number: u16, pub title: &'static str, pub icon: &'static str, pub chosen: bool }

#[derive(Clone, PartialEq, Debug)]
pub struct Lamp { pub address: String, pub label: String, pub on: bool }

#[derive(Clone, PartialEq, Debug)]
pub struct View {
    pub heading: String,
    pub on: bool,
    pub lamps: Vec<Lamp>,
    pub status: String,
    pub connected: bool,
    pub page: Page,
    pub can_hsi: bool,
    pub can_scene: bool,
    pub sliders: Vec<Slider>,
    pub tiles: Vec<Tile>,
    pub hue: u16,
    pub sat: u16,
    pub preview: Rgb,
    pub preview_text: String,
    pub presets: Vec<String>,
    pub selected: String,
    /// Delete has been pressed once
    pub confirming: bool,
    pub use_label: &'static str,
}

pub fn to_rgb(hue: u16, sat: u16) -> Rgb {
    [5.0, 3.0, 1.0].map(|offset: f32| {
        let k = (offset + f32::from(hue) / 60.0) % 6.0;
        ((1.0 - f32::from(sat) / 100.0 * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u8
    })
}

/// Point relative to the wheel centre -> (hue, saturation).
pub fn wheel_pick(dx: f32, dy: f32, radius: f32) -> (u16, u16) {
    let hue = (-dy).atan2(dx).to_degrees().round().rem_euclid(360.0) as u16;
    (hue, (dx.hypot(dy) / radius * 100.0).round().min(100.0) as u16)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round() as u8)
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

pub struct Session {
    commands: Option<UnboundedSender<Request>>,
    closed: mpsc::Receiver<()>,
    status: Status,
    tab: Kind,
    /// the presets page is open
    browsing: bool,
    colour: [u16; 3],
    white: [u16; 2], // brightness, kelvin
    effect: u16,
    fx: BTreeMap<&'static str, u16>,
    /// scene number and brightness, for lights with fixed scenes
    scene: [u16; 2],
    path: PathBuf,
    presets: Presets,
    broken: Option<String>,
    selected: Option<String>,
    deleting: Option<String>,
    /// Sent to the light but not yet written to the last-settings file.
    unsaved: Option<Kind>,
    /// When that file last changed, to notice command line changes.
    seen: Option<SystemTime>,
    devices: Devices,
    devices_seen: Option<SystemTime>,
}

impl Session {
    pub fn new() -> Self {
        let status = Status(Default::default());
        status.set("Starting...");
        let (commands, receiver) = unbounded_channel();
        let (done, closed) = mpsc::channel();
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
        let mut session = Session {
            commands: Some(commands),
            closed,
            status,
            tab: Kind::Colour,
            browsing: false,
            colour: [0, 100, 30],
            white: [30, 5600],
            effect: 1,
            fx: CONTROLS.iter().map(|c| (c.0, c.4)).collect(),
            scene: [1, 30],
            path,
            presets,
            broken,
            selected: None,
            deleting: None,
            unsaved: None,
            seen: None,
            devices: load_devices(),
            devices_seen: modified(&devices_path()),
        };
        session.reload();
        session
    }

    /// Call a few times a second: keeps the files and the window in step.
    pub fn tick(&mut self) {
        if self.unsaved.is_some() {
            self.save_last();
        } else if modified(&last_path()) != self.seen {
            self.reload();
        }
        if modified(&devices_path()) != self.devices_seen {
            self.devices_seen = modified(&devices_path());
            self.devices = load_devices();
        }
    }

    /// Call once the window is gone: saves, then disconnects.
    pub fn close(&mut self) {
        self.save_last();
        self.commands = None; // tells the worker to disconnect
        let _ = self.closed.recv_timeout(Duration::from_secs(5));
    }

    pub fn view(&self) -> View {
        let can = abilities(&self.devices);
        let tab = match self.tab {
            Kind::Colour if !can.rgb => Kind::White,
            Kind::Effect if !can.effects => Kind::White,
            tab => tab,
        };
        let page = match tab {
            _ if self.browsing => Page::Presets,
            Kind::White => Page::Cct,
            Kind::Effect => Page::Scene,
            _ => Page::Hsi,
        };
        let names: Vec<String> = self.devices.values().map(|d| lights::model_name(&d.0).to_owned()).collect();
        let lamps = self.devices.iter().zip(&names).map(|((address, (_, on)), name)| {
            // two of one model are told apart by the end of their address
            let twin = names.iter().filter(|n| *n == name).count() > 1;
            let label = if twin { format!("{name} {}", &address[address.len().saturating_sub(5)..]) } else { name.clone() };
            Lamp { address: address.clone(), label, on: *on }
        }).collect();
        let ticked: Vec<&str> = self.devices.values().filter(|d| d.1).map(|d| lights::model_name(&d.0)).collect();

        let brightness = vec![[0x60; 3], [0xff; 3]];
        let percent = |key, title, value| Slider { key, title, value, low: 0, high: 100, text: format!("{title}: {value}%"), track: brightness.clone() };
        let sliders = match tab {
            Kind::White => {
                let [bri, kelvin] = self.white;
                let cct = Slider { key: "cct", title: "CCT", value: kelvin / 100, low: can.coolest, high: can.warmest, text: format!("CCT: {kelvin}K"), track: vec![WARM, [0xff; 3], COOL] };
                vec![cct, percent("bri", "Brightness", bri)]
            }
            Kind::Effect if can.scenes => vec![percent("bri", "Brightness", self.scene[1])],
            Kind::Effect => controls(self.effect).map(|key| {
                let &(_, title, low, high, _) = CONTROLS.iter().find(|c| c.0 == key).unwrap();
                let v = self.fx[key];
                let shown = match key {
                    "low" | "bri" | "sat" => format!("{v}%"),
                    "temp" | "temp2" => format!("{v}00K"),
                    "hue" | "hue2" => format!("{v}\u{b0}"),
                    "car" => CAR[v as usize].into(),
                    "mix" => MIX[v as usize].into(),
                    _ => v.to_string(),
                };
                let track = match key {
                    "temp" | "temp2" => vec![WARM, [0xff; 3], COOL],
                    "hue" | "hue2" => (0..=6).map(|i| to_rgb(i * 60 % 360, 100)).collect(),
                    "bri" | "low" => brightness.clone(),
                    _ => Vec::new(),
                };
                Slider { key, title, value: v, low, high, text: format!("{title}: {shown}"), track }
            }).collect(),
            _ => vec![percent("bri", "Brightness", self.colour[2])],
        };

        let tile = |chosen: u16| move |(index, (title, icon)): (usize, (&'static str, &'static str))| {
            let number = index as u16 + 1;
            Tile { number, title, icon, chosen: number == chosen }
        };
        let tiles = match tab {
            Kind::Effect if can.scenes => SCENES.into_iter().zip(SCENE_ICONS).enumerate().map(tile(self.scene[0])).collect(),
            Kind::Effect => EFFECTS.iter().map(|e| e.0).zip(EFFECT_ICONS).enumerate().map(tile(self.effect)).collect(),
            _ => Vec::new(),
        };

        let dim = |colour: Rgb, bri: u16| mix([0; 3], colour, 0.2 + 0.8 * f32::from(bri) / 100.0);
        let (preview, preview_text) = if tab == Kind::White {
            let [bri, kelvin] = self.white;
            let at = (f32::from(kelvin) - 2500.0) / 7500.0;
            (dim(mix(WARM, [0xc4, 0xe4, 0xff], (at * 1.6).clamp(0.0, 1.0)), bri), format!("{bri}%  ·  {kelvin}K"))
        } else {
            let [hue, sat, bri] = self.colour;
            (dim(to_rgb(hue, sat), bri), format!("{bri}%  ·  {hue}\u{b0}  ·  {sat}%"))
        };

        let status = self.status.get();
        View {
            heading: if ticked.is_empty() { "Neewer Light".into() } else { ticked.join(" · ") },
            on: is_on(),
            lamps,
            connected: status.starts_with("Connected"),
            status,
            page,
            can_hsi: can.rgb,
            can_scene: can.effects,
            sliders,
            tiles,
            hue: self.colour[0],
            sat: self.colour[1],
            preview,
            preview_text,
            presets: self.presets.keys().cloned().collect(),
            selected: self.selected.clone().unwrap_or_default(),
            confirming: self.selected.is_some() && self.deleting == self.selected,
            use_label: match tab { Kind::White => "Use CCT", Kind::Effect => "Use scene", _ => "Use HSI" },
        }
    }

    /// The tab whose controls are on screen.
    fn current(&self) -> Kind {
        let can = abilities(&self.devices);
        match self.tab {
            Kind::Colour if !can.rgb => Kind::White,
            Kind::Effect if !can.effects => Kind::White,
            tab => tab,
        }
    }

    pub fn open(&mut self, page: Page) {
        self.browsing = page == Page::Presets;
        match page {
            Page::Cct => self.tab = Kind::White,
            Page::Hsi => self.tab = Kind::Colour,
            Page::Scene => self.tab = Kind::Effect,
            Page::Presets => {}
        }
    }

    pub fn slide(&mut self, key: &str, value: u16) {
        let tab = self.current();
        let Some(slider) = self.view().sliders.into_iter().find(|s| s.key == key) else { return };
        let value = value.clamp(slider.low, slider.high);
        if value == slider.value {
            return;
        }
        match tab {
            Kind::White if key == "cct" => self.white[1] = value * 100,
            Kind::White => self.white[0] = value,
            Kind::Effect if abilities(&self.devices).scenes => self.scene[1] = value,
            Kind::Effect => { self.fx.insert(slider.key, value); }
            _ => self.colour[2] = value,
        }
        self.apply(tab);
    }

    /// Hue and saturation from the colour wheel.
    pub fn wheel(&mut self, hue: u16, sat: u16) {
        let new = [hue % 360, sat.min(100)];
        if new != self.colour[..2] {
            self.colour[..2].copy_from_slice(&new);
            self.apply(Kind::Colour);
        }
    }

    pub fn pick(&mut self, number: u16) {
        if abilities(&self.devices).scenes {
            self.scene[0] = number.clamp(1, SCENES.len() as u16);
        } else {
            self.effect = number.clamp(1, EFFECTS.len() as u16);
        }
        self.apply(Kind::Effect);
    }

    /// The "Use" button: send what the page shows.
    pub fn apply_shown(&mut self) {
        self.apply(self.current());
    }

    pub fn power(&mut self, on: bool) {
        self.send(Action::Power(on));
        if let Err(error) = save_power(on) {
            self.status.set(format!("Could not save the power state: {error}"));
        }
    }

    pub fn find(&self) {
        if let Some(commands) = &self.commands {
            let _ = commands.send(Request::Sync);
        }
    }

    pub fn toggle_lamp(&mut self, address: &str) {
        let Some(device) = self.devices.get_mut(address) else { return };
        device.1 = !device.1;
        if let Err(error) = save_devices(&self.devices) {
            self.status.set(format!("Could not save the list of lights: {error}"));
        }
        self.devices_seen = modified(&devices_path());
        self.find();
    }

    pub fn select(&mut self, label: &str) {
        self.selected = self.presets.contains_key(label).then(|| label.to_owned());
        self.deleting = None;
    }

    pub fn use_preset(&mut self, label: &str) {
        let Some((mode, values)) = self.presets.get(label).cloned() else { return };
        self.select(label);
        self.show(&mode, &values);
        // the preset's own values, even where the ticked lights would show another list
        self.send(Action::from_entry(&mode, &values));
    }

    /// Save what the last open tab shows.
    pub fn save(&mut self, name: &str) {
        let label = name.trim().to_owned();
        if label.is_empty() {
            return self.status.set("Type a preset name first");
        }
        let mut changed = self.presets.clone();
        changed.insert(label.clone(), self.settings(self.current(), abilities(&self.devices).scenes));
        self.store(changed);
        self.select(&label);
    }

    /// Once to ask, twice to delete.
    pub fn delete(&mut self) {
        if self.selected.is_some() && self.deleting != self.selected {
            self.deleting = self.selected.clone();
        } else if let Some(label) = self.selected.take() {
            self.deleting = None;
            let mut changed = self.presets.clone();
            changed.remove(&label);
            self.store(changed);
        }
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

    fn send(&mut self, action: Action) {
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
            self.unsaved = kind;
        }
    }

    /// Send what the given tab currently shows.
    fn apply(&mut self, kind: Kind) {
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

    fn store(&mut self, changed: Presets) {
        if let Some(message) = &self.broken {
            return self.status.set(message.clone());
        }
        match save_presets(&changed, &self.path) {
            Ok(()) => self.presets = changed,
            Err(error) => self.status.set(format!("Could not save presets: {error}")),
        }
    }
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
    fn wheel_and_colours() {
        assert_eq!(wheel_pick(100.0, 0.0, 100.0), (0, 100));
        assert_eq!(wheel_pick(0.0, -50.0, 100.0), (90, 50));
        assert_eq!(wheel_pick(0.0, 500.0, 100.0), (270, 100)); // dragging outside the wheel
        assert_eq!(to_rgb(0, 100), [255, 0, 0]);
        assert_eq!(to_rgb(120, 50), [128, 255, 128]);
    }
}
