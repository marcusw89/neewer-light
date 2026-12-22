//! Packets the light understands, and the settings that go into them.
pub fn packet(tag: u8, data: &[u8]) -> Vec<u8> {
    let mut body = vec![0x78, tag, data.len() as u8];
    body.extend_from_slice(data);
    body.push(body.iter().fold(0, |sum, b| sum.wrapping_add(*b)));
    body
}

pub fn power(on: bool) -> Vec<u8> {
    packet(0x81, &[if on { 1 } else { 2 }])
}

pub fn color([hue, sat, bri]: [u16; 3]) -> Vec<u8> {
    let [low, high] = hue.to_le_bytes();
    packet(0x86, &[low, high, sat as u8, bri as u8])
}

/// Effect number - 1 -> (name, parameters in the order the light expects them).
/// Layouts follow NeewerLite; welding, INT loop and TV screen follow NeewerLite-Python.
pub const EFFECTS: [(&str, &[&str]); 17] = [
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
pub const FIXED: [(&str, u16); 3] = [("gm", 50), ("hsi", 1), ("zero", 0)];

/// (key, title, lowest, highest, start)
pub const CONTROLS: [(&str, &str, u16, u16, u16); 11] = [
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

pub const CAR: [&str; 5] = ["Red", "Blue", "Red and blue", "White and blue", "Red, blue, white"];

pub const MIX: [&str; 3] = ["Single colour", "Colour", "Combined"];

/// Parameters of an effect that have a slider.
pub fn controls(number: u16) -> impl Iterator<Item = &'static str> {
    EFFECTS[number as usize - 1].1.iter().copied().filter(|key| !FIXED.iter().any(|f| f.0 == *key))
}

/// The scenes of older lights, in the order of their numbers.
pub const SCENES: [&str; 9] = ["Squad car", "Ambulance", "Fire engine", "Fireworks", "Party", "Candlelight", "Paparazzi", "Screen", "Lightning"];

#[derive(Clone, Copy, PartialEq)]
pub enum Kind { Power, Colour, White, Effect }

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
    }
}
