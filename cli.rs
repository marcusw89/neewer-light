//! Commands without a window, and the webcam watcher.
use std::{fs, time::Duration};

use tokio::signal::unix::{SignalKind, signal};

use crate::{lights::Action, link::{send_once, switch}, protocol::controls, store::*};

pub const USAGE: &str = "usage: neewer-light [on | off | toggle | brighter | dimmer | preset NAME | watch]";

/// Change the brightness of a setting by 10 points.
pub fn step((mode, values): &mut Entry, up: bool) {
    let index = match mode.as_str() {
        "colour" => 2,
        "white" => 0,
        "scene" => 1,
        _ => 1 + controls(values[0]).position(|key| key == "bri").unwrap(), // every effect has it
    };
    values[index] = if up { (values[index] + 10).min(100) } else { values[index].saturating_sub(10) };
}

/// Command line words -> the command to send, and the settings it puts on the light.
pub fn parse_args(args: &[String], presets: &Presets, last: &Presets, on: bool) -> Result<(Action, Option<Entry>), String> {
    let switch = |on| Ok((Action::Power(on), None));
    let show = |entry: Entry| Ok((Action::from_entry(&entry.0, &entry.1), Some(entry)));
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

/// Readings (2 s apart) between tries, so hotkeys get the lock in between.
const RETRY_AFTER: u32 = 5;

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

/// Put the light where the camera wants it. `ours`: the watcher switched it on and has not yet
/// managed to switch it off, so a failed "off" is tried again after the next camera use.
pub fn follow(ours: &mut bool, active: bool, on: bool, switch: impl FnOnce(bool) -> Result<(), String>) -> Result<(), String> {
    if active {
        switch(true)?;
        *ours |= !on;
    } else if *ours {
        switch(false)?;
        *ours = false;
    }
    Ok(())
}

/// Whether to act now: the camera just flipped, or it is still in use and the light has not been
/// reached. `waited` counts readings since a failure; None means nothing failed.
pub fn due(flipped: bool, active: bool, waited: &mut Option<u32>) -> bool {
    if flipped {
        return true;
    }
    let Some(readings) = waited.as_mut().filter(|_| active) else { return false };
    *readings += 1;
    *readings >= RETRY_AFTER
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
    let mut waited = None;
    loop {
        let stopped = runtime.block_on(async { tokio::time::timeout(Duration::from_secs(2), stop.recv()).await.is_ok() });
        if stopped {
            return if ours { lock().and_then(|_lock| switch(false)) } else { Ok(()) };
        }
        let flipped = settled(&mut active, &mut previous, camera_in_use());
        if !due(flipped, active, &mut waited) {
            continue;
        }
        let result = lock().and_then(|_lock| follow(&mut ours, active, is_on(), switch));
        waited = result.is_err().then_some(0);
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
    let mut last: Presets = load_own(&last_path(), load_presets);
    let (action, used) = parse_args(args, &presets, &last, is_on())?;
    if let Action::Power(on) = action {
        return switch(on);
    }
    send_once(action)?;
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
    use super::*;

    #[test]
    fn command_line() {
        let words = |text: &str| text.split(' ').map(String::from).collect::<Vec<_>>();
        let presets = Presets::from([("desk".into(), ("white".into(), vec![30, 5600]))]);
        let last = Presets::from([("last".into(), ("white".into(), vec![95, 5600]))]);
        let data = |text: &str, on| parse_args(&words(text), &presets, &last, on).unwrap().0;
        assert_eq!(data("on", false), Action::Power(true));
        assert_eq!(data("off", true), Action::Power(false));
        assert_eq!(data("toggle", false), Action::Power(true));
        assert_eq!(data("toggle", true), Action::Power(false));
        assert_eq!(data("preset desk", false), Action::White([30, 5600]));
        assert_eq!(data("brighter", true), Action::White([100, 5600]));
        assert_eq!(data("dimmer", true), Action::White([85, 5600]));
        for bad in ["preset", "preset nope", "on now", "--help"] {
            assert!(parse_args(&words(bad), &presets, &last, false).is_err(), "{bad}");
        }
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
    fn watcher_still_owns_a_light_it_failed_to_switch_off() {
        let (ok, fail) = (|_| Ok(()), |_| Err("unreachable".to_string()));
        let mut ours = false;
        follow(&mut ours, true, false, ok).unwrap();
        assert!(follow(&mut ours, false, true, fail).is_err());
        follow(&mut ours, true, true, ok).unwrap(); // still saved as on
        assert!(ours);
        follow(&mut ours, false, true, ok).unwrap();
        assert!(!ours);
        // already on before the camera: left alone; a failed "on" claims nothing
        follow(&mut ours, true, true, ok).unwrap();
        assert!(!ours);
        assert!(follow(&mut ours, true, false, fail).is_err() && !ours);
    }

    #[test]
    fn failure_is_retried_while_the_camera_is_on() {
        let mut waited = Some(0);
        let tries = [(); 5].map(|_| due(false, true, &mut waited));
        assert_eq!(tries, [false, false, false, false, true]);
        assert!(!due(false, false, &mut Some(9))); // camera closed
        assert!(!due(false, true, &mut None)); // nothing failed
        assert!(due(true, false, &mut None));
    }

    #[test]
    fn camera_needs_two_readings() {
        let (mut active, mut previous) = (false, false);
        let flips = [true, false, true, true, true, false, false].map(|r| settled(&mut active, &mut previous, r));
        assert_eq!(flips, [false, false, false, true, false, false, true]);
    }
}
