//! Which Neewer model a light is, and the bytes it understands.
//! Models and command formats come from NeewerLite (MIT, github.com/keefo/NeewerLite).
//! Only the GL1C has been tried on real hardware.

// NeewerLite's license, for the model table and formats taken from it:
//
// MIT License
//
// Copyright (c) 2021 Xu Lian
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.
use crate::protocol::{EFFECTS, controls, packet, power, color};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum White {
    /// brightness, temperature, tint and two zeros
    Full,
    /// brightness and temperature
    Short,
    /// brightness and temperature as two commands, for white-only lights
    Split,
    /// with the light's address
    Mac,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Effects {
    None,
    /// nine fixed scenes with only a brightness
    Nine,
    /// the seventeen effects
    Sub,
    /// the seventeen effects, sent with the light's address
    Mac,
}

#[derive(Clone, Copy)]
pub struct Model {
    pub rgb: bool,
    pub coolest: u16,
    pub warmest: u16,
    white: White,
    mac: bool,
    pub effects: Effects,
}

/// What a light is asked to do, before it is put in any one model's format.
#[derive(Clone, PartialEq, Debug)]
pub enum Action {
    Power(bool),
    /// hue, saturation, brightness
    Colour([u16; 3]),
    /// brightness, kelvin
    White([u16; 2]),
    /// effect number, then a value for each of its sliders
    Effect(Vec<u16>),
    /// scene number, brightness
    Scene([u16; 2]),
}

/// (type, colour, coolest and warmest in hundreds of K, white command, address in commands, effects)
const MODELS: [(u8, bool, u16, u16, White, bool, Effects); 60] = [
    (3, true, 32, 56, White::Full, false, Effects::Nine),
    (4, false, 32, 56, White::Full, false, Effects::None),
    (5, true, 32, 56, White::Full, false, Effects::Nine),
    (6, true, 25, 85, White::Short, false, Effects::None),
    (7, false, 32, 56, White::Full, false, Effects::None),
    (8, true, 32, 56, White::Full, false, Effects::Mac),
    (9, true, 32, 56, White::Full, false, Effects::None),
    (11, true, 32, 56, White::Full, false, Effects::None),
    (12, true, 32, 56, White::Full, false, Effects::None),
    (14, false, 32, 56, White::Full, false, Effects::None),
    (15, true, 32, 56, White::Full, false, Effects::None),
    (16, true, 25, 85, White::Full, false, Effects::Mac),
    (18, true, 32, 56, White::Full, false, Effects::None),
    (19, true, 32, 56, White::Full, false, Effects::None),
    (20, true, 32, 56, White::Full, false, Effects::Mac),
    (21, true, 32, 56, White::Full, false, Effects::None),
    (22, true, 27, 65, White::Full, false, Effects::Mac),
    (25, true, 32, 56, White::Mac, false, Effects::Mac),
    (26, true, 32, 56, White::Mac, false, Effects::None),
    (27, false, 32, 56, White::Split, false, Effects::None),
    (28, false, 32, 56, White::Split, false, Effects::None),
    (29, true, 32, 56, White::Short, false, Effects::None),
    (30, false, 32, 56, White::Split, false, Effects::None),
    (31, false, 32, 56, White::Full, false, Effects::None),
    (32, true, 32, 56, White::Full, false, Effects::None),
    (33, false, 29, 70, White::Split, false, Effects::None),
    (34, true, 25, 100, White::Mac, false, Effects::Mac),
    (37, false, 32, 56, White::Split, false, Effects::None),
    (38, false, 32, 56, White::Split, false, Effects::None),
    (39, true, 29, 70, White::Full, false, Effects::Sub),
    (40, true, 25, 85, White::Full, false, Effects::Sub),
    (42, true, 25, 100, White::Mac, true, Effects::Mac),
    (43, true, 32, 56, White::Short, false, Effects::None),
    (44, false, 32, 56, White::Split, false, Effects::None),
    (45, false, 32, 56, White::Split, false, Effects::None),
    (46, false, 32, 56, White::Split, false, Effects::None),
    (47, false, 32, 56, White::Split, false, Effects::None),
    (49, true, 27, 65, White::Full, false, Effects::Mac),
    (50, false, 32, 56, White::Split, false, Effects::None),
    (51, false, 32, 56, White::Split, false, Effects::None),
    (52, false, 32, 56, White::Split, false, Effects::None),
    (53, false, 32, 56, White::Split, false, Effects::None),
    (54, false, 32, 56, White::Split, false, Effects::None),
    (55, false, 32, 56, White::Split, false, Effects::None),
    (56, true, 32, 56, White::Short, false, Effects::None),
    (57, true, 32, 56, White::Short, false, Effects::None),
    (58, false, 32, 56, White::Split, false, Effects::None),
    (59, true, 32, 56, White::Full, false, Effects::None),
    (60, false, 32, 56, White::Split, false, Effects::None),
    (61, false, 32, 56, White::Split, false, Effects::None),
    (62, true, 32, 56, White::Full, false, Effects::Mac),
    (63, false, 32, 56, White::Split, false, Effects::None),
    (66, false, 27, 65, White::Split, false, Effects::None),
    (67, false, 29, 70, White::Full, false, Effects::None),
    (69, true, 25, 85, White::Short, false, Effects::Mac),
    (70, false, 27, 65, White::Full, false, Effects::None),
    (71, true, 25, 100, White::Mac, true, Effects::Mac),
    (87, true, 27, 65, White::Mac, true, Effects::Mac),
    (88, true, 27, 65, White::Mac, true, Effects::Mac),
    (89, true, 25, 100, White::Mac, true, Effects::Mac),
];

/// Product numbers some lights advertise instead of a model name.
const CODES: [(&str, &str); 31] = [
    ("20200015", "RGB1"), ("20200037", "SL90"), ("20240073", "SL90"), ("20200049", "RGB1200"),
    ("20210006", "Apollo 150D"), ("20210007", "RGB C80"), ("20210012", "CB60 RGB"), ("20210018", "BH-30S RGB"),
    ("20210034", "MS60B"), ("20210035", "MS60C"), ("20210036", "TL60 RGB"), ("20210037", "CB200B"),
    ("20220014", "CB60B"), ("20220016", "PL60C"), ("20220035", "MS150B"), ("20220041", "AS600B"),
    ("20220043", "FS150B"), ("20220046", "RP19C"), ("20220051", "CB100C"), ("20220055", "CB300B"),
    ("20220057", "SL90 Pro"), ("20230021", "BH-30S RGB"), ("20230025", "RGB1200"), ("20230031", "TL120C"),
    ("20230042", "HS60C"), ("20230050", "FS230 5600K"), ("20230051", "FS230B"), ("20230052", "FS150 5600K"),
    ("20230064", "TL60 RGB"), ("20230112", "CB120B"), ("20240063", "BH20C"),
];

/// Model names without "RGB" or "SL" in them; the first that matches wins.
const PLAIN: [(&str, u8); 46] = [
    ("ZY", 23), ("ER1", 23), ("DL200", 35), ("X2", 27), ("CB200B", 28), ("Apollo 150D", 24), ("MS60C", 25),
    ("MS60B", 30), ("CB60B", 31), ("RGB62", 40), ("GM16", 36), ("FS150B", 37), ("MS150B", 38), ("DL300", 41),
    ("T100C", 44), ("A19C 220V", 45), ("A19C(E26)", 46), ("CB300B", 47), ("R360", 48), ("CB100C", 49),
    ("TL120C", 50), ("RL45B", 52), ("FS230 5600K", 53), ("FS150 5600K", 54), ("FS230B", 55), ("20220041", 58),
    ("PL60C", 60), ("BH40C", 61), ("GR18C", 62), ("RP19C", 63), ("VL67C", 65), ("TL97C", 64), ("HS60C", 87),
    ("HS60B", 66), ("TL40", 67), ("Q200", 68), ("TL21C", 69), ("MS150C", 73), ("CB200C", 74), ("FS150C", 75),
    ("MS60", 78), ("MS150", 79), ("CB300C", 82), ("CB120B", 70), ("AP150C-2", 83), ("CB300", 81),
];

/// Whether an advertised Bluetooth name is one of the lights handled here.
/// "NH-" (Neewer Home) lights speak another protocol and are left out.
pub fn is_light(name: &str) -> bool {
    let name = name.to_uppercase();
    ["NEEWER", "NW-", "NWR"].iter().any(|start| name.starts_with(start))
        || name.strip_prefix("SL").is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == ' '))
}

/// "NEEWER-GL1C" or "NW-20220057&00000000" -> the model name.
pub fn model_name(advertised: &str) -> &str {
    if let Some(rest) = advertised.strip_prefix("NWR").or_else(|| advertised.strip_prefix("NEEWER")) {
        return rest.get(1..).unwrap_or_default();
    }
    let Some(rest) = advertised.strip_prefix("NW-") else { return advertised };
    let code = rest.rsplit_once('&').map_or(rest, |(code, _)| code);
    CODES.iter().find(|c| c.0 == code).map_or(code, |c| c.1)
}

/// NeewerLite's type number for a light; 0 is one it does not know.
fn type_number(advertised: &str) -> u8 {
    let raw = advertised.to_uppercase();
    let name = model_name(advertised);
    let has = |part: &str| name.contains(part);
    // these go by the advertised name first
    if raw.contains("HS60C PRO") || raw.contains("HS60C-PRO") || raw.contains("HS60CPRO") { return 88 }
    if raw.contains("HS60 PRO LITE") || raw.contains("HS60-PRO-LITE") || raw.contains("HS60PROLITE") { return 87 }
    if raw.contains("HS60C") || raw.starts_with("NW-20230042") { return 87 }
    if raw.starts_with("NW-20240073") || raw.starts_with("NW-20200037") { return 71 }
    if raw.contains("BH20C") || raw.starts_with("NW-20240063") { return 89 }

    if has("SRP") || has("RP18-P") { return 1 }
    if has("RP18B PRO") { return 51 }
    if has("SNL") { return if has("SNL960") || has("SNL1320") || has("SNL1920") { 13 } else { 7 } }
    if has("NL") { return 2 }
    if has("GL1") { return if has("GL1 PRO") { 33 } else if has("GL1C") { 39 } else { 4 } }
    if has("ZK-RY") { return 17 }
    if !has("RGB") && !has("SL") {
        return PLAIN.iter().find(|p| has(p.0)).map_or(0, |p| p.1);
    }
    if !has("RGB") {
        return if has("SL90 Pro") { 34 } else if has("SL90") { 14 } else { 6 };
    }
    if name == "RGB1" || has("RGB1-A") { return 8 }
    if has("RGB176") { return if has("RGB176 A1") { 20 } else { 5 } }
    if has("RGB18(II)") { return 57 }
    if has("RGB1200") { return if raw.contains("20230025") { 43 } else { 18 } }
    if has("CL124 RGB(II)") { return 56 }
    if has("CL124-RGB") { return 19 }
    if has("RGB C80") || has("RGBC80") { return 21 }
    if has("CB60 RGB") { return 22 }
    if has("BH-30S RGB") { return if raw.contains("20230021") { 42 } else { 26 } }
    if has("TL60 RGB") { return if raw.contains("20230064") { 59 } else { 32 } }
    if has("RGB62") { return 40 }
    if ["RGB480", "RGB530", "RGB660", "RGB530 PRO", "RGB660 PRO", "RGB-P200", "RGB450", "RGB650"].iter().any(|n| name.eq_ignore_ascii_case(n)) { return 3 }
    if has("RGB-P280") { return 29 }
    if has("RGB18") { return 9 }
    if has("RGB190") { return 11 }
    if has("RGB960") || has("RGB1320") || has("RGB1920") { return 12 }
    if has("RGB140") { return 15 }
    if has("RGB168") { return 16 }
    0
}

/// An unknown light gets only what nearly all of them take: power, brightness and temperature.
pub fn model(advertised: &str) -> Model {
    let number = type_number(advertised);
    let (_, rgb, coolest, warmest, white, mac, effects) = MODELS.iter().copied().find(|m| m.0 == number)
        .unwrap_or((0, false, 32, 56, White::Full, false, Effects::None));
    Model { rgb, coolest, warmest, white, mac, effects }
}

impl Model {
    /// The packets that make this light do `action`; none if it cannot.
    pub fn encode(&self, action: &Action, address: [u8; 6]) -> Vec<Vec<u8>> {
        // newer formats put the address and then the usual tag in front of the values
        let addressed = |tag: u8, sub: u8, data: &[u8]| packet(tag, &[&address[..], &[sub], data].concat());
        match action {
            Action::Power(on) if self.mac => vec![addressed(0x8d, 0x81, &[if *on { 1 } else { 2 }])],
            Action::Power(on) => vec![power(*on)],
            Action::Colour(_) if !self.rgb => vec![],
            Action::Colour([hue, sat, bri]) if self.mac => {
                let [low, high] = hue.to_le_bytes();
                vec![addressed(0x8f, 0x86, &[low, high, *sat as u8, *bri as u8, 0])]
            }
            Action::Colour(values) => vec![color(*values)],
            Action::White([bri, kelvin]) => {
                let (bri, temp) = (*bri as u8, (kelvin / 100).clamp(self.coolest, self.warmest) as u8);
                match self.white {
                    // 50 = no green/magenta tint
                    White::Full => vec![packet(0x87, &[bri, temp, 50, 0, 0])],
                    White::Short => vec![packet(0x87, &[bri, temp])],
                    White::Split => vec![packet(0x82, &[bri]), packet(0x83, &[temp])],
                    White::Mac => vec![addressed(0x90, 0x87, &[bri, temp, 50, 4])],
                }
            }
            Action::Scene([number, bri]) if self.effects == Effects::Nine => vec![packet(0x88, &[*bri as u8, *number as u8])],
            Action::Effect(values) if matches!(self.effects, Effects::Sub | Effects::Mac) => {
                let number = values[0];
                let mut sliders = controls(number).zip(values[1..].iter().copied());
                let mut data = vec![number as u8];
                for &key in EFFECTS[number as usize - 1].1 {
                    let value = match key {
                        "gm" => 50,
                        "hsi" => 1,
                        "zero" => 0,
                        _ => sliders.find(|s| s.0 == key).map_or(0, |s| s.1),
                    };
                    // the addressed form of INT loop and TV screen is shorter
                    let left_out = self.effects == Effects::Mac
                        && (matches!(key, "hsi" | "zero") || (number == 15 && key == "low"));
                    if !left_out {
                        data.push(value as u8);
                        if key.starts_with("hue") {
                            data.push((value >> 8) as u8);
                        }
                    }
                }
                vec![match self.effects {
                    Effects::Mac => addressed(0x91, 0x8b, &data),
                    _ => packet(0x8b, &data),
                }]
            }
            Action::Scene(_) | Action::Effect(_) => vec![],
        }
    }
}

impl Action {
    /// Takes a preset's mode and values as `load_presets` returns them.
    pub fn from_entry(mode: &str, values: &[u16]) -> Action {
        match mode {
            "colour" => Action::Colour([values[0], values[1], values[2]]),
            "white" => Action::White([values[0], values[1]]),
            "scene" => Action::Scene([values[0], values[1]]),
            _ => Action::Effect(values.to_vec()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDRESS: [u8; 6] = [0xf7, 0xac, 0x16, 0xf1, 0x58, 0x96];

    fn hex(packets: Vec<Vec<u8>>) -> String {
        packets.concat().iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn names() {
        for (advertised, number) in [("NEEWER-GL1C", 39), ("NEEWER-GL1", 4), ("NEEWER-GL1 PRO", 33), ("NEEWER-RGB660 PRO", 3),
            ("NEEWER-SNL530", 7), ("NW-RGB176 A1", 20), ("NW-20220057&00000000", 34), ("NW-20210012&FFFFFFFF", 22),
            ("NW-20240063&00000000", 89), ("NW-20230021&1", 42), ("NEEWER-SL80", 6), ("NEEWER-SOMETHING", 0)] {
            assert_eq!(type_number(advertised), number, "{advertised}");
        }
        assert!(is_light("NEEWER-GL1C") && is_light("NW-RGB62") && is_light("SL90-123456"));
        assert!(!is_light("NH-PD20250030") && !is_light("Sleep Speaker") && !is_light("SLATE"));
    }

    #[test]
    fn gl1c_bytes() {
        let light = model("NEEWER-GL1C");
        assert_eq!(hex(light.encode(&Action::Power(true), ADDRESS)), "78810101fb");
        assert_eq!(hex(light.encode(&Action::Colour([0, 100, 30]), ADDRESS)), "7886040000641e84");
        assert!(hex(light.encode(&Action::White([30, 5600]), ADDRESS)).starts_with("7887051e38320000"));
        assert!(hex(light.encode(&Action::Effect(vec![1, 30, 56, 5]), ADDRESS)).starts_with("788b04011e3805"));
        // hue loop: both hues take two bytes
        assert!(hex(light.encode(&Action::Effect(vec![12, 30, 0, 360, 5]), ADDRESS)).starts_with("788b070c1e0000680105"));
        assert!(light.encode(&Action::Scene([1, 30]), ADDRESS).is_empty());
    }

    #[test]
    fn other_models() {
        // the examples in NeewerLite's source
        let new = model("NW-20240063&00000000");
        assert_eq!(hex(new.encode(&Action::Power(true), ADDRESS)), "788d08f7ac16f15896810127");
        assert_eq!(hex(new.encode(&Action::Colour([69, 92, 50]), ADDRESS)), "788f0cf7ac16f15896864500 5c320004".replace(' ', ""));
        assert!(hex(new.encode(&Action::White([30, 5600]), ADDRESS)).starts_with("78900bf7ac16f15896871e383204"));
        assert!(hex(new.encode(&Action::Effect(vec![15, 9, 30, 56, 5]), ADDRESS)).starts_with("789 10cf7ac16f158968b0f1e383205".replace(' ', "").as_str()));
        // white only: no colour, no effects, temperature held to its range
        let plain = model("NEEWER-SNL530");
        assert!(plain.encode(&Action::Colour([0, 100, 30]), ADDRESS).is_empty());
        assert!(hex(plain.encode(&Action::White([30, 7000]), ADDRESS)).starts_with("7887051e38"));
        assert!(hex(model("NEEWER-RGB660 PRO").encode(&Action::Scene([2, 30]), ADDRESS)).starts_with("7888021e02"));
        assert!(hex(model("NW-20230031&1").encode(&Action::White([30, 5600]), ADDRESS)).starts_with("7882011e"));
    }

    #[test]
    fn every_model_takes_every_action() {
        let all = |number: u16| [number].into_iter().chain(controls(number).map(|_| 1)).collect();
        for row in MODELS {
            let light = Model { rgb: row.1, coolest: row.2, warmest: row.3, white: row.4, mac: row.5, effects: row.6 };
            for number in 1..=17 {
                light.encode(&Action::Effect(all(number)), ADDRESS);
            }
        }
    }
}
