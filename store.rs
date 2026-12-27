//! What is kept in ~/.config/neewer-light.
use std::{collections::BTreeMap, fs, io, path::{Path, PathBuf}, time::SystemTime};

use crate::protocol::{CONTROLS, controls};

/// {name: [mode, slider values]}
pub type Presets = BTreeMap<String, (String, Vec<u16>)>;

pub fn presets_path() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config/neewer-light/presets.json")
}

/// A damaged file is an error, so it is never saved over.
pub fn load_presets(path: &Path) -> io::Result<Presets> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Presets::new()),
        Err(error) => return Err(error),
    };
    let mut presets: Presets = serde_json::from_str(&text)?;
    for (mode, values) in presets.values_mut() {
        let expected = match mode.as_str() {
            "colour" => Some(3),
            "white" | "scene" => Some(2),
            "effect" => values.first().filter(|n| (1..=17).contains(*n)).map(|n| 1 + controls(*n).count()),
            _ => None,
        };
        if expected != Some(values.len()) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("bad preset values: {mode} {values:?}")));
        }
        let limits: Vec<(u16, u16)> = match mode.as_str() {
            "colour" => vec![(0, 360), (0, 100), (0, 100)],
            "white" => vec![(0, 100), (2500, 10000)],
            "scene" => vec![(1, 9), (0, 100)],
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

pub fn save_presets(presets: &Presets, path: &Path) -> io::Result<()> {
    write_whole(path, &serde_json::to_string_pretty(presets)?)
}

/// Never leaves a half-written file.
fn write_whole(path: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, text)?;
    fs::rename(temp, path)
}

pub type Entry = (String, Vec<u16>);

/// Every light seen: {address: (advertised name, ticked)}. Commands go to the ticked ones.
pub type Devices = BTreeMap<String, (String, bool)>;

pub fn devices_path() -> PathBuf {
    presets_path().with_file_name("devices.json")
}

pub fn load_devices() -> Devices {
    load_own(&devices_path(), |path| Ok(serde_json::from_str(&fs::read_to_string(path)?)?))
}

/// For files the app rewrites by itself: a damaged one is set aside as `.bad`, not saved over.
pub fn load_own<T: Default>(path: &Path, load: impl FnOnce(&Path) -> io::Result<T>) -> T {
    load(path).unwrap_or_else(|error| {
        if matches!(error.kind(), io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof) {
            let aside = path.with_extension("json.bad");
            eprintln!("{} is damaged ({error}), moving it to {}", path.display(), aside.display());
            if let Err(error) = fs::rename(path, aside) {
                eprintln!("Could not move it: {error}");
            }
        }
        T::default()
    })
}

pub fn save_devices(devices: &Devices) -> io::Result<()> {
    write_whole(&devices_path(), &serde_json::to_string_pretty(devices)?)
}

/// Where the last used settings are kept, in the same format as presets.
pub fn last_path() -> PathBuf {
    presets_path().with_file_name("last.json")
}

pub fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Whether the light was last switched on from this PC. Its own button is not seen.
pub fn is_on() -> bool {
    fs::read_to_string(presets_path().with_file_name("power")).is_ok_and(|text| text == "on")
}

pub fn save_power(on: bool) -> io::Result<()> {
    let path = presets_path().with_file_name("power");
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(path, if on { "on" } else { "off" })
}

/// Held while a command runs, so quick key presses take turns. Freed when dropped or on exit.
pub fn lock() -> Result<fs::File, String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_round_trip_and_reject_damage() {
        let folder = std::env::temp_dir().join(format!("neewer-test-{}", std::process::id()));
        let path = folder.join("sub/presets.json");
        assert!(load_presets(&path).unwrap().is_empty());
        let presets = Presets::from([("desk".into(), ("white".into(), vec![30, 5600]))]);
        save_presets(&presets, &path).unwrap();
        assert_eq!(load_presets(&path).unwrap(), presets);
        fs::write(&path, r#"{"x":["white",[500,1]]}"#).unwrap();
        assert_eq!(load_presets(&path).unwrap()["x"].1, [100, 2500]);
        for bad in [r#"{"x":["white",[1]]}"#, r#"{"x":["effect",[99]]}"#, r#"{"x":["effect",[]]}"#, "{"] {
            fs::write(&path, bad).unwrap();
            assert!(load_presets(&path).is_err(), "{bad}");
        }
        // a file the app rewrites itself is kept aside when damaged
        assert!(load_own::<Presets>(&path, load_presets).is_empty());
        assert_eq!(fs::read_to_string(path.with_extension("json.bad")).unwrap(), "{");
        assert!(!path.exists());
        fs::remove_dir_all(folder).unwrap();
    }
}
