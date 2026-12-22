//! Control a NEEWER-GL1C light over Bluetooth LE.
use std::{cell::Cell, collections::BTreeMap, fs, io, path::{Path, PathBuf}, process::ExitCode, sync::{Arc, Mutex, mpsc}, thread, time::{Duration, SystemTime}};

use bluer::{Adapter, AdapterEvent, Device, Uuid, gatt::{WriteOp, remote::{Characteristic, CharacteristicWriteRequest}}};
use eframe::egui::{self, Color32, Key, Sense, Stroke, vec2};
use futures::StreamExt;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

const NAME: &str = "NEEWER-GL1C";
const WRITE_UUID: Uuid = Uuid::from_u128(0x69400002_b5a3_f393_e0a9_e50e24dcca99);
const BG: Color32 = Color32::from_rgb(0x16, 0x17, 0x1b);
const CARD: Color32 = Color32::from_rgb(0x22, 0x24, 0x2a);
const ACCENT: Color32 = Color32::from_rgb(0x5b, 0x8c, 0xff);

fn packet(tag: u8, data: &[u8]) -> Vec<u8> {
    let mut body = vec![0x78, tag, data.len() as u8];
    body.extend_from_slice(data);
    body.push(body.iter().fold(0, |sum, b| sum.wrapping_add(*b)));
    body
}

fn power(on: bool) -> Vec<u8> {
    packet(0x81, &[if on { 1 } else { 2 }])
}

fn color([hue, sat, bri]: [u16; 3]) -> Vec<u8> {
    let [low, high] = hue.to_le_bytes();
    packet(0x86, &[low, high, sat as u8, bri as u8])
}

fn white([bri, kelvin]: [u16; 2]) -> Vec<u8> {
    // 50 = no green/magenta tint
    packet(0x87, &[bri as u8, (kelvin / 100) as u8, 50, 0, 0])
}

/// Effect number - 1 -> (name, parameters in the order the light expects them).
/// Layouts follow NeewerLite; welding, INT loop and TV screen follow NeewerLite-Python.
const EFFECTS: [(&str, &[&str]); 17] = [
    ("Lightning", &["bri", "temp", "speed"]),
    ("Paparazzi", &["bri", "temp", "gm", "speed"]),
    ("Defective bulb", &["bri", "temp", "gm", "speed"]),
    ("Explosion", &["bri", "temp", "gm", "speed", "sparks"]),
    ("Welding", &["low", "bri", "temp", "gm", "speed"]),
    ("CCT flash", &["bri", "temp", "gm", "speed"]),
    ("Hue flash", &["bri", "hue", "sat", "speed"]),
    ("CCT pulse", &["bri", "temp", "gm", "speed"]),
    ("Hue pulse", &["bri", "hue", "sat", "speed"]),
    ("Cop car", &["bri", "car", "speed"]),
    ("Candlelight", &["low", "bri", "temp", "gm", "speed", "sparks"]),
    ("Hue loop", &["bri", "hue", "hue2", "speed"]),
    ("CCT loop", &["bri", "temp", "temp2", "speed"]),
    ("INT loop", &["hsi", "low", "bri", "hue", "zero", "speed"]),
    ("TV screen", &["low", "bri", "temp", "gm", "speed"]),
    ("Fireworks", &["bri", "mix", "speed", "sparks"]),
    ("Party", &["bri", "mix", "speed"]),
];
/// Sent as is, no control.
const FIXED: [(&str, u16); 3] = [("gm", 50), ("hsi", 1), ("zero", 0)];

/// (key, title, lowest, highest, start)
const CONTROLS: [(&str, &str, u16, u16, u16); 11] = [
    ("low", "Lowest brightness", 0, 100, 10),
    ("bri", "Brightness", 0, 100, 30),
    ("temp", "Temperature", 29, 70, 56),
    ("temp2", "Second temperature", 29, 70, 32),
    ("hue", "Hue", 0, 360, 0),
    ("hue2", "Second hue", 0, 360, 240),
    ("sat", "Saturation", 0, 100, 100),
    ("car", "Colours", 0, 4, 2),
    ("mix", "Colours", 0, 2, 2),
    ("speed", "Speed", 1, 10, 5),
    ("sparks", "Sparks", 1, 10, 5),
];
const CAR: [&str; 5] = ["Red", "Blue", "Red and blue", "White and blue", "Red, blue, white"];
const MIX: [&str; 3] = ["Single colour", "Colour", "Combined"];

/// Parameters of an effect that have a slider.
fn controls(number: u16) -> impl Iterator<Item = &'static str> {
    EFFECTS[number as usize - 1].1.iter().copied().filter(|key| !FIXED.iter().any(|f| f.0 == *key))
}

fn effect(number: u16, values: &BTreeMap<&str, u16>) -> Vec<u8> {
    let mut data = vec![number as u8];
    for key in EFFECTS[number as usize - 1].1 {
        let value = FIXED.iter().find(|f| f.0 == *key).map_or_else(|| values[key], |f| f.1);
        data.push(value as u8);
        if key.starts_with("hue") {
            data.push((value >> 8) as u8);
        }
    }
    packet(0x8b, &data)
}

/// {name: [mode, slider values]}
type Presets = BTreeMap<String, (String, Vec<u16>)>;

fn presets_path() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config/neewer-light/presets.json")
}

/// A damaged file is an error, so it is never saved over.
fn load_presets(path: &Path) -> io::Result<Presets> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Presets::new()),
        Err(error) => return Err(error),
    };
    let mut presets: Presets = serde_json::from_str(&text)?;
    for (mode, values) in presets.values_mut() {
        let expected = match mode.as_str() {
            "colour" => Some(3),
            "white" => Some(2),
            "effect" => values.first().filter(|n| (1..=17).contains(*n)).map(|n| 1 + controls(*n).count()),
            _ => None,
        };
        if expected != Some(values.len()) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("bad preset values: {mode} {values:?}")));
        }
        let limits: Vec<(u16, u16)> = match mode.as_str() {
            "colour" => vec![(0, 360), (0, 100), (0, 100)],
            "white" => vec![(0, 100), (2900, 7000)],
            _ => [(1, 17)].into_iter().chain(controls(values[0]).map(|key| {
                let c = CONTROLS.iter().find(|c| c.0 == key).unwrap();
                (c.2, c.3)
            })).collect(),
        };
        for (value, (low, high)) in values.iter_mut().zip(limits) {
            *value = (*value).clamp(low, high);
        }
    }
    Ok(presets)
}

fn save_presets(presets: &Presets, path: &Path) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, serde_json::to_string_pretty(presets)?)?;
    fs::rename(temp, path) // never leaves a half-written file
}

/// The command that shows a preset. Takes values as `load_presets` returns them.
fn preset_command(mode: &str, values: &[u16]) -> (Kind, Vec<u8>) {
    match mode {
        "colour" => (Kind::Colour, color([values[0], values[1], values[2]])),
        "white" => (Kind::White, white([values[0], values[1]])),
        _ => {
            let fx = controls(values[0]).zip(values[1..].iter().copied()).collect();
            (Kind::Effect, effect(values[0], &fx))
        }
    }
}

const USAGE: &str = "usage: neewer-light [on | off | toggle | brighter | dimmer | preset NAME | watch]";

type Entry = (String, Vec<u16>);

/// Change the brightness of a setting by 10 points.
fn step((mode, values): &mut Entry, up: bool) {
    let index = match mode.as_str() {
        "colour" => 2,
        "white" => 0,
        _ => 1 + controls(values[0]).position(|key| key == "bri").unwrap(), // every effect has it
    };
    values[index] = if up { (values[index] + 10).min(100) } else { values[index].saturating_sub(10) };
}

/// Command line words -> the command to send, and the settings it puts on the light.
fn parse_args(args: &[String], presets: &Presets, last: &Presets, on: bool) -> Result<((Kind, Vec<u8>), Option<Entry>), String> {
    let switch = |on| Ok(((Kind::Power, power(on)), None));
    let show = |entry: Entry| Ok((preset_command(&entry.0, &entry.1), Some(entry)));
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["on"] => switch(true),
        ["off"] => switch(false),
        ["toggle"] => switch(!on),
        [word @ ("brighter" | "dimmer")] => {
            let mut entry = last.get("last").cloned().unwrap_or_else(|| ("colour".into(), vec![0, 100, 30]));
            step(&mut entry, word == "brighter");
            show(entry)
        }
        ["preset", name] => show(presets.get(name).ok_or_else(|| format!("No preset called {name:?}"))?.clone()),
        _ => Err(USAGE.into()),
    }
}

/// Where the last used settings are kept, in the same format as presets.
fn last_path() -> PathBuf {
    presets_path().with_file_name("last.json")
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Whether the light was last switched on from this PC. Its own button is not seen.
fn is_on() -> bool {
    fs::read_to_string(presets_path().with_file_name("power")).is_ok_and(|text| text == "on")
}

fn save_power(on: bool) -> io::Result<()> {
    let path = presets_path().with_file_name("power");
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(path, if on { "on" } else { "off" })
}

fn switch(on: bool) -> Result<(), String> {
    send_once((Kind::Power, power(on)))?;
    save_power(on).map_err(|e| format!("Could not save the power state: {e}"))
}

/// Held while a command runs, so quick key presses take turns. Freed when dropped or on exit.
fn lock() -> Result<fs::File, String> {
    let path = presets_path().with_file_name("lock");
    let open = || {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let file = fs::File::create(&path)?;
        file.lock()?;
        Ok(file)
    };
    open().map_err(|e: io::Error| format!("Could not lock {}: {e}", path.display()))
}

/// Whether any of this user's processes has a camera open.
// shortcut: polls every open file; watch the device with inotify if this ever shows up in CPU use
fn camera_in_use() -> bool {
    let Ok(processes) = fs::read_dir("/proc") else { return false };
    processes
        .flatten()
        .filter_map(|process| fs::read_dir(process.path().join("fd")).ok())
        .flat_map(|files| files.flatten())
        .any(|file| fs::read_link(file.path()).is_ok_and(|to| to.to_string_lossy().starts_with("/dev/video")))
}

/// True when `active` flips: only after two readings agree, as apps open cameras briefly to list them.
fn settled(active: &mut bool, previous: &mut bool, reading: bool) -> bool {
    let flip = reading == *previous && reading != *active;
    *previous = reading;
    *active ^= flip;
    flip
}

/// Light on while a camera is in use. A light that was already on is left on.
/// When stopped (logout, `systemctl stop`), switches off a light it switched on.
fn watch() -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    let mut stop = {
        let _context = runtime.enter();
        signal(SignalKind::terminate()).map_err(|e| e.to_string())?
    };
    let (mut active, mut previous, mut ours) = (false, false, false);
    loop {
        let stopped = runtime.block_on(async { tokio::time::timeout(Duration::from_secs(2), stop.recv()).await.is_ok() });
        if stopped {
            return if active && ours { lock().and_then(|_lock| switch(false)) } else { Ok(()) };
        }
        if !settled(&mut active, &mut previous, camera_in_use()) {
            continue;
        }
        let result = lock().and_then(|_lock| {
            if active {
                ours = !is_on();
            } else if !ours {
                return Ok(());
            }
            switch(active)
        });
        if let Err(error) = result {
            eprintln!("{error}");
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind { Power, Colour, White, Effect }

#[derive(Clone)]
struct Status(Arc<Mutex<String>>, egui::Context);

impl Status {
    fn set(&self, text: impl Into<String>) {
        *self.0.lock().unwrap() = text.into();
        self.1.request_repaint();
    }
    fn get(&self) -> String {
        self.0.lock().unwrap().clone()
    }
}

async fn find_light(adapter: &Adapter) -> bluer::Result<Option<Device>> {
    // A light already connected to this PC does not advertise, so look there first.
    for address in adapter.device_addresses().await? {
        let device = adapter.device(address)?;
        if device.name().await?.as_deref() == Some(NAME) && device.is_connected().await? {
            return Ok(Some(device));
        }
    }
    let events = adapter.discover_devices_with_changes().await?;
    let search = async {
        futures::pin_mut!(events);
        while let Some(event) = events.next().await {
            if let AdapterEvent::DeviceAdded(address) = event {
                let device = adapter.device(address)?;
                // BlueZ remembers absent devices; only one that is advertising has a signal strength.
                if device.name().await?.as_deref() == Some(NAME) && device.rssi().await?.is_some() {
                    return Ok(Some(device));
                }
            }
        }
        Ok(None)
    };
    tokio::time::timeout(Duration::from_secs(10), search).await.unwrap_or(Ok(None))
}

/// The light, its control channel, and whether this process opened the connection.
type Link = (Device, Characteristic, bool);

async fn connect(status: &Status) -> Result<Link, String> {
    let text = |error: bluer::Error| error.to_string();
    status.set("Searching for light...");
    let adapter = bluer::Session::new().await.map_err(text)?.default_adapter().await.map_err(text)?;
    let device = find_light(&adapter).await.map_err(text)?.ok_or("Light not found. Is it on, with its phone app closed?")?;
    let opened = !device.is_connected().await.map_err(text)?;
    if opened {
        device.connect().await.map_err(text)?;
    }
    for service in device.services().await.map_err(text)? {
        for characteristic in service.characteristics().await.map_err(text)? {
            if characteristic.uuid().await.map_err(text)? == WRITE_UUID {
                status.set("Connected");
                return Ok((device, characteristic, opened));
            }
        }
    }
    Err("The light has no control channel".into())
}

/// Keep only the newest command of each kind; the latest action is sent last.
fn queue(pending: &mut Vec<(Kind, Vec<u8>)>, command: (Kind, Vec<u8>)) {
    pending.retain(|(kind, _)| *kind != command.0);
    pending.push(command);
}

/// Bluetooth worker. Ends when the sender is dropped, returning the connection
/// for the caller to close, and whether the last commands got through.
async fn run_link(mut commands: UnboundedReceiver<(Kind, Vec<u8>)>, status: Status) -> (Option<Link>, Result<(), String>) {
    let mut link: Option<Link> = None;
    let mut pending = Vec::new();
    let mut retried = false;
    let request = CharacteristicWriteRequest { op_type: WriteOp::Command, ..Default::default() };
    loop {
        let result: Result<(), String> = async {
            if !match &link { Some((device, ..)) => device.is_connected().await.unwrap_or(false), None => false } {
                link = Some(connect(&status).await?);
            }
            loop {
                while let Ok(command) = commands.try_recv() {
                    queue(&mut pending, command);
                }
                let Some((_, data)) = pending.first() else { return Ok(()) };
                let (_, characteristic, _) = link.as_ref().unwrap();
                characteristic.write_ext(data, &request).await.map_err(|e| e.to_string())?;
                pending.remove(0); // only once sent, so a retry still has it
                tokio::time::sleep(Duration::from_millis(50)).await; // the light drops commands sent faster than this
            }
        }
        .await;
        match &result {
            Ok(()) => retried = false,
            Err(_) if !retried => {
                retried = true;
                link = None;
                continue;
            }
            Err(error) => {
                retried = false;
                pending.clear();
                link = None;
                while commands.try_recv().is_ok() {}
                status.set(format!("{error} (move a control to retry)"));
            }
        }
        let Some(command) = commands.recv().await else { return (link, result) };
        queue(&mut pending, command);
    }
}

/// Send one command without opening a window.
fn send_once(command: (Kind, Vec<u8>)) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let (sender, receiver) = unbounded_channel();
        let _ = sender.send(command); // the receiver is right here
        drop(sender);
        let (link, result) = run_link(receiver, Status(Default::default(), Default::default())).await;
        // leave a connection that an open window is using
        if let Some((device, _, true)) = link {
            let _ = device.disconnect().await;
        }
        result
    })
}

/// Point relative to the wheel centre -> (hue, saturation).
fn wheel_pick(dx: f32, dy: f32, radius: f32) -> (u16, u16) {
    let hue = (-dy).atan2(dx).to_degrees().round().rem_euclid(360.0) as u16;
    (hue, (dx.hypot(dy) / radius * 100.0).round().min(100.0) as u16)
}

fn wheel_point(hue: u16, sat: u16, radius: f32) -> egui::Vec2 {
    let angle = f32::from(hue).to_radians();
    vec2(angle.cos(), -angle.sin()) * radius * f32::from(sat) / 100.0
}

fn to_colour(hue: u16, sat: u16) -> Color32 {
    let channel = |offset: f32| {
        let k = (offset + f32::from(hue) / 60.0) % 6.0;
        ((1.0 - f32::from(sat) / 100.0 * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u8
    };
    Color32::from_rgb(channel(5.0), channel(3.0), channel(1.0))
}

/// Angle is hue, distance from the centre is saturation. Click, drag or use the arrow keys.
fn colour_wheel(ui: &mut egui::Ui, [hue, sat, _]: &mut [u16; 3], size: f32) -> bool {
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
fn slider(ui: &mut egui::Ui, title: &str, value: &mut u16, low: u16, high: u16, shown: impl Fn(u16) -> String) -> bool {
    ui.add_space(6.0);
    let label = ui.horizontal(|ui| {
        let label = ui.label(title);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(shown(*value)));
        label
    });
    ui.spacing_mut().slider_width = ui.available_width();
    ui.add(egui::Slider::new(value, low..=high).show_value(false)).labelled_by(label.inner.id).changed()
}

fn accent_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(text).color(Color32::from_rgb(0x0b, 0x10, 0x20))).fill(ACCENT)
}

struct App {
    commands: Option<UnboundedSender<(Kind, Vec<u8>)>>,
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
                    if let (Some((device, ..)), _) = run_link(receiver, worker_status).await {
                        let _ = device.disconnect().await; // closing anyway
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
        };
        app.reload();
        app
    }

    /// Show what was last used; nothing is sent to the light.
    fn reload(&mut self) {
        let path = last_path();
        self.seen = modified(&path);
        if let Ok(last) = load_presets(&path) {
            for key in ["colour", "white", "effect", "last"] {
                if let Some((mode, values)) = last.get(key) {
                    self.show(mode, values);
                }
            }
        }
    }

    fn save_last(&mut self) {
        let Some(sent) = self.unsaved.take() else { return };
        let mut last: Presets = [Kind::Colour, Kind::White, Kind::Effect]
            .map(|kind| self.settings(kind))
            .into_iter()
            .map(|entry| (entry.0.clone(), entry))
            .collect();
        last.insert("last".into(), self.settings(sent));
        let path = last_path();
        if let Err(error) = save_presets(&last, &path) {
            self.status.set(format!("Could not save the last settings: {error}"));
        }
        self.seen = modified(&path);
    }

    fn send(&self, kind: Kind, data: Vec<u8>) {
        if let Some(commands) = &self.commands {
            let _ = commands.send((kind, data));
        }
        if kind != Kind::Power {
            self.unsaved.set(Some(kind));
        }
    }

    fn power(&self, on: bool) {
        self.send(Kind::Power, power(on));
        if let Err(error) = save_power(on) {
            self.status.set(format!("Could not save the power state: {error}"));
        }
    }

    /// Send what the given tab currently shows.
    fn apply(&self, kind: Kind) {
        let data = match kind {
            Kind::Colour => color(self.colour),
            Kind::White => white(self.white),
            Kind::Effect => effect(self.effect, &self.fx),
            Kind::Power => return,
        };
        self.send(kind, data);
    }

    /// A tab's settings in preset form.
    fn settings(&self, kind: Kind) -> (String, Vec<u16>) {
        let (mode, values) = match kind {
            Kind::White => ("white", self.white.to_vec()),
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
        self.apply(self.tab);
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
        changed.insert(label, self.settings(self.tab));
        self.store(changed);
    }

    /// `height` is what the window can show, to size the wheel and the effect list.
    fn tabs(&mut self, ui: &mut egui::Ui, height: f32) {
        ui.horizontal(|ui| {
            for (kind, title) in [(Kind::Colour, "Colour"), (Kind::White, "White"), (Kind::Effect, "Effects")] {
                ui.selectable_value(&mut self.tab, kind, title);
            }
        });
        ui.separator();
        let mut changed = false;
        match self.tab {
            Kind::White => {
                let [bri, kelvin] = &mut self.white;
                changed |= slider(ui, "Brightness", bri, 0, 100, |v| format!("{v}%"));
                let mut hundreds = *kelvin / 100;
                if slider(ui, "Temperature", &mut hundreds, 29, 70, |v| format!("{v}00 K")) {
                    *kelvin = hundreds * 100;
                    changed = true;
                }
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
        ui.ctx().request_repaint_after(Duration::from_secs(1));

        let margin = |fill| egui::Frame::new().fill(fill).inner_margin(12);
        egui::Panel::top("header").frame(margin(BG)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Neewer GL1C");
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

fn run_command(args: &[String]) -> Result<(), String> {
    if args == ["watch"] {
        return watch();
    }
    // before reading the settings, so each step starts from the one before
    let _lock = lock()?;
    let presets = match args.first().map(String::as_str) {
        Some("preset") => load_presets(&presets_path()).map_err(|e| format!("Could not read presets: {e}"))?,
        _ => Presets::new(),
    };
    let mut last = load_presets(&last_path()).unwrap_or_default();
    let (command, used) = parse_args(args, &presets, &last, is_on())?;
    if command.0 == Kind::Power {
        return switch(command.1 == power(true));
    }
    send_once(command)?;
    // an open window picks this up
    if let Some(entry) = used {
        last.insert(entry.0.clone(), entry.clone());
        last.insert("last".into(), entry);
        save_presets(&last, &last_path()).map_err(|e| format!("Could not save the last settings: {e}"))?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let result = if args.is_empty() { open_window().map_err(|e| e.to_string()) } else { run_command(&args) };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn open_window() -> eframe::Result {
    let viewport = egui::ViewportBuilder::default()
        .with_app_id("neewer-light")
        .with_title("Neewer GL1C")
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

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn packets() {
        assert_eq!(hex(&power(true)), "78810101fb");
        assert_eq!(hex(&power(false)), "78810102fc");
        assert_eq!(hex(&color([0, 100, 30])), "7886040000641e84");
        assert_eq!(color([360, 100, 30])[3..5], [0x68, 0x01]);
        assert!(hex(&white([30, 5600])).starts_with("7887051e38320000"));
        let values = BTreeMap::from([("bri", 30), ("temp", 56), ("speed", 5), ("hue", 0), ("hue2", 360)]);
        assert!(hex(&effect(1, &values)).starts_with("788b04011e3805"));
        assert!(hex(&effect(12, &values)).starts_with("788b070c1e0000680105"));
        let all: BTreeMap<_, _> = CONTROLS.iter().map(|c| (c.0, 1)).collect();
        for number in 1..=17 {
            effect(number, &all);
        }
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

    #[test]
    fn newest_command_of_each_kind_wins() {
        let mut pending = Vec::new();
        for command in [(Kind::Colour, vec![1]), (Kind::Power, vec![2]), (Kind::Colour, vec![3])] {
            queue(&mut pending, command);
        }
        assert!(pending.iter().map(|c| c.1[0]).eq([2, 3]));
    }

    #[test]
    fn command_line() {
        let words = |text: &str| text.split(' ').map(String::from).collect::<Vec<_>>();
        let presets = Presets::from([("desk".into(), ("white".into(), vec![30, 5600]))]);
        let last = Presets::from([("last".into(), ("white".into(), vec![95, 5600]))]);
        let data = |text: &str, on| parse_args(&words(text), &presets, &last, on).unwrap().0 .1;
        assert_eq!(data("on", false), power(true));
        assert_eq!(data("off", true), power(false));
        assert_eq!(data("toggle", false), power(true));
        assert_eq!(data("toggle", true), power(false));
        assert_eq!(data("preset desk", false), white([30, 5600]));
        assert_eq!(data("brighter", true), white([100, 5600]));
        assert_eq!(data("dimmer", true), white([85, 5600]));
        for bad in ["preset", "preset nope", "on now", "--help"] {
            assert!(parse_args(&words(bad), &presets, &last, false).is_err(), "{bad}");
        }
        assert_eq!(preset_command("effect", &[1, 30, 56, 5]).1, effect(1, &BTreeMap::from([("bri", 30), ("temp", 56), ("speed", 5)])));
    }

    #[test]
    fn brightness_steps() {
        let mut colour = ("colour".to_string(), vec![0, 100, 5]);
        step(&mut colour, false);
        assert_eq!(colour.1, [0, 100, 0]);
        let mut welding = ("effect".to_string(), vec![5, 10, 30, 56, 50, 5]); // "low" comes before "bri"
        step(&mut welding, true);
        assert_eq!(welding.1, [5, 10, 40, 56, 50, 5]);
    }

    #[test]
    fn camera_needs_two_readings() {
        let (mut active, mut previous) = (false, false);
        let flips = [true, false, true, true, true, false, false].map(|r| settled(&mut active, &mut previous, r));
        assert_eq!(flips, [false, false, false, true, false, false, true]);
    }

    #[test]
    fn presets_round_trip_and_reject_damage() {
        let folder = std::env::temp_dir().join(format!("neewer-test-{}", std::process::id()));
        let path = folder.join("sub/presets.json");
        assert!(load_presets(&path).unwrap().is_empty());
        let presets = Presets::from([("desk".into(), ("white".into(), vec![30, 5600]))]);
        save_presets(&presets, &path).unwrap();
        assert_eq!(load_presets(&path).unwrap(), presets);
        fs::write(&path, r#"{"x":["white",[500,1]]}"#).unwrap();
        assert_eq!(load_presets(&path).unwrap()["x"].1, [100, 2900]);
        for bad in [r#"{"x":["white",[1]]}"#, r#"{"x":["effect",[99]]}"#, r#"{"x":["effect",[]]}"#, "{"] {
            fs::write(&path, bad).unwrap();
            assert!(load_presets(&path).is_err(), "{bad}");
        }
        fs::remove_dir_all(folder).unwrap();
    }
}
