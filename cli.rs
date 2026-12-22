//! Commands without a window, and the webcam watcher.
use std::{fs, time::Duration};

use tokio::signal::unix::{SignalKind, signal};

use crate::{link::{send_once, switch}, protocol::*, store::*};

pub const USAGE: &str = "usage: neewer-light [on | off | toggle | brighter | dimmer | preset NAME | watch]";

/// Change the brightness of a setting by 10 points.
pub fn step((mode, values): &mut Entry, up: bool) {
    let index = match mode.as_str() {
        "colour" => 2,
        "white" => 0,
        _ => 1 + controls(values[0]).position(|key| key == "bri").unwrap(), // every effect has it
    };
    values[index] = if up { (values[index] + 10).min(100) } else { values[index].saturating_sub(10) };
}

/// Command line words -> the command to send, and the settings it puts on the light.
pub fn parse_args(args: &[String], presets: &Presets, last: &Presets, on: bool) -> Result<((Kind, Vec<u8>), Option<Entry>), String> {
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

/// Whether any of this user's processes has a camera open.
// shortcut: polls every open file; watch the device with inotify if this ever shows up in CPU use
pub fn camera_in_use() -> bool {
    let Ok(processes) = fs::read_dir("/proc") else { return false };
    processes
        .flatten()
        .filter_map(|process| fs::read_dir(process.path().join("fd")).ok())
        .flat_map(|files| files.flatten())
        .any(|file| fs::read_link(file.path()).is_ok_and(|to| to.to_string_lossy().starts_with("/dev/video")))
}

/// True when `active` flips: only after two readings agree, as apps open cameras briefly to list them.
pub fn settled(active: &mut bool, previous: &mut bool, reading: bool) -> bool {
    let flip = reading == *previous && reading != *active;
    *previous = reading;
    *active ^= flip;
    flip
}

/// Light on while a camera is in use. A light that was already on is left on.
/// When stopped (logout, `systemctl stop`), switches off a light it switched on.
pub fn watch() -> Result<(), String> {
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

pub fn run_command(args: &[String]) -> Result<(), String> {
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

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
}
