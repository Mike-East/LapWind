//! The settings file model. Parsing and checking only; the service reads and writes the file.
//!
//! A file is used whole or not at all: any error, including one bad value, rejects all of it,
//! so a damaged file can never be half-applied.

use serde::{Deserialize, Serialize};

use crate::{
    Rgb,
    control::FanControl,
    fan::Mode,
    keyboard::{Brightness, Direction, Effect, PaletteColour, Speed},
};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// The mode chosen last, restored at start.
    pub mode: Mode,
    /// Lighting applied when each mode is chosen. Absent: lighting is left alone.
    pub lighting: ModeLighting,
    /// What the fans do in Quiet and Gaming. Turbo is always full speed.
    pub fans: ModeFans,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModeFans {
    pub quiet: FanControl,
    pub gaming: FanControl,
}

impl ModeFans {
    /// Turbo has no fan settings: `None`.
    pub fn get(&self, mode: Mode) -> Option<&FanControl> {
        match mode {
            Mode::Quiet => Some(&self.quiet),
            Mode::Gaming => Some(&self.gaming),
            Mode::Turbo => None,
        }
    }
    pub fn set(&mut self, mode: Mode, control: FanControl) {
        match mode {
            Mode::Quiet => self.quiet = control,
            Mode::Gaming => self.gaming = control,
            Mode::Turbo => {}
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModeLighting {
    pub quiet: Option<Lighting>,
    pub gaming: Option<Lighting>,
    pub turbo: Option<Lighting>,
}

impl ModeLighting {
    pub fn get(&self, mode: Mode) -> Option<&Lighting> {
        match mode {
            Mode::Quiet => self.quiet.as_ref(),
            Mode::Gaming => self.gaming.as_ref(),
            Mode::Turbo => self.turbo.as_ref(),
        }
    }
    pub fn set(&mut self, mode: Mode, lighting: Option<Lighting>) {
        *match mode {
            Mode::Quiet => &mut self.quiet,
            Mode::Gaming => &mut self.gaming,
            Mode::Turbo => &mut self.turbo,
        } = lighting;
    }
}

/// Either part may be absent, which leaves that light as it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Lighting {
    pub keyboard: Option<KeyboardLight>,
    pub lightbar: Option<LightbarLight>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum KeyboardLight {
    Off,
    /// One colour on every key; brightness 0-50.
    Colour {
        colour: Rgb,
        brightness: u8,
    },
    /// A built-in effect; brightness 0-50, speed 0-10.
    Effect {
        effect: Effect,
        brightness: u8,
        #[serde(default = "default_speed")]
        speed: u8,
        #[serde(default = "default_palette")]
        colour: PaletteColour,
        #[serde(default = "default_direction")]
        direction: Direction,
    },
}

fn default_speed() -> u8 {
    5
}
fn default_palette() -> PaletteColour {
    PaletteColour::Random
}
fn default_direction() -> Direction {
    Direction::Right
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum LightbarLight {
    Off,
    Colour { colour: Rgb },
    Rainbow,
}

impl Lighting {
    /// Checks every value against the hardware's limits.
    pub fn check(&self) -> Result<(), String> {
        match self.keyboard {
            Some(KeyboardLight::Colour { brightness, .. }) => {
                Brightness::new(brightness).map_err(|e| e.to_string())?;
            }
            Some(KeyboardLight::Effect { brightness, speed, .. }) => {
                Brightness::new(brightness).map_err(|e| e.to_string())?;
                Speed::new(speed).map_err(|e| e.to_string())?;
            }
            Some(KeyboardLight::Off) | None => {}
        }
        Ok(())
    }
}

impl Settings {
    /// Reads a settings file's text. An empty file gives the defaults.
    pub fn parse(text: &str) -> Result<Settings, String> {
        let s: Settings = toml::from_str(text).map_err(|e| e.message().to_string())?;
        for mode in Mode::ALL {
            if let Some(l) = s.lighting.get(mode) {
                l.check().map_err(|e| format!("lighting for {}: {e}", mode.name()))?;
            }
            if let Some(f) = s.fans.get(mode) {
                f.check(mode).map_err(|e| format!("fans in {}: {e}", mode.name()))?;
            }
        }
        Ok(s)
    }

    pub fn to_text(&self) -> String {
        let body = toml::to_string_pretty(self).unwrap_or_default();
        format!("# Lapwind settings. Written by the Lapwind service; a damaged file is ignored.\n\n{body}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T-SVC-01: a damaged or hand-edited settings file must be rejected as a whole (so the
    /// service falls back to the defaults with a warning), never crash it or be half-applied.
    #[test]
    fn damaged_files_are_rejected_whole() {
        let good = "mode = \"gaming\"\n\n[lighting.gaming.keyboard]\nkind = \"colour\"\ncolour = \"#FF2200\"\nbrightness = 30\n\n[fans.quiet]\ncontrol = \"curve\"\nsource = \"hotter\"\ncurve = [[50, 30], [70, 50], [80, 80]]\n\n[fans.gaming]\ncontrol = \"target\"\ncpu_c = 80\ngpu_c = 75\n";
        let s = Settings::parse(good).unwrap();
        assert_eq!(s.mode, Mode::Gaming);
        // What the service writes, it reads back the same.
        assert_eq!(Settings::parse(&s.to_text()).unwrap(), s);
        assert_eq!(Settings::parse("").unwrap(), Settings::default());

        let damaged = [
            // Cut off part-way, as after a power cut during a write.
            &good[..good.len() - 12],
            // Not text at all.
            "\u{0}\u{1}\u{fffd}\u{fffd}PK\u{3}\u{4}",
            // A mode that does not exist.
            "mode = \"warp\"",
            // One value out of range in an otherwise good file: the mode must not be used either.
            "mode = \"turbo\"\n[lighting.quiet.keyboard]\nkind = \"colour\"\ncolour = \"red\"\nbrightness = 99\n",
            "mode = \"turbo\"\n[lighting.quiet.keyboard]\nkind = \"effect\"\neffect = \"wave\"\nbrightness = 20\nspeed = 11\n",
            "[lighting.turbo.lightbar]\nkind = \"colour\"\ncolour = \"#12345\"\n",
            // A misspelt or unknown setting.
            "mode = \"quiet\"\nfan_speed = 0\n",
            // Fan settings that break the safety rules, or do not fit the mode.
            "[fans.quiet]\ncontrol = \"curve\"\nsource = \"cpu\"\ncurve = [[50, 20], [70, 50]]\n",
            "[fans.quiet]\ncontrol = \"curve\"\nsource = \"cpu\"\ncurve = [[50, 60], [70, 40]]\n",
            "[fans.gaming]\ncontrol = \"curve\"\nsource = \"separate\"\ncurve = [[50, 40]]\n",
            "[fans.gaming]\ncontrol = \"target\"\ncpu_c = 95\ngpu_c = 75\n",
            "[fans.quiet]\ncontrol = \"target\"\ncpu_c = 80\ngpu_c = 75\n",
            "[fans.turbo]\ncontrol = \"auto\"\n",
            "[fans.quiet]\ncontrol = \"manual\"\n",
            // Wrong types.
            "mode = 3",
            "[lighting]\nquiet = \"red\"",
        ];
        for text in damaged {
            assert!(Settings::parse(text).is_err(), "accepted: {text:?}");
        }
    }
}
