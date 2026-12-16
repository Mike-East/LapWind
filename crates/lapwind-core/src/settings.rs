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
    /// One lighting for every mode, or (an advanced choice) one for each mode.
    pub lighting: LightingSettings,
    /// What the fans do in Quiet and Gaming. Turbo always uses the firmware's own fan control.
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

/// One lighting for every mode (the default), or, as an advanced choice, one for each mode.
/// There is no "leave unchanged": every lighting is complete.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LightingSettings {
    /// Each mode uses its own lighting. Off: `all` is used in every mode.
    pub per_mode: bool,
    /// The lighting for every mode. Absent until it is first set: until then Lapwind does not
    /// touch the lights.
    pub all: Option<Lighting>,
    /// Each mode's own lighting, used while `per_mode` is on. Kept while it is off.
    pub quiet: Option<Lighting>,
    pub gaming: Option<Lighting>,
    pub turbo: Option<Lighting>,
}

impl LightingSettings {
    /// A mode's own lighting.
    pub fn get(&self, mode: Mode) -> Option<&Lighting> {
        match mode {
            Mode::Quiet => self.quiet.as_ref(),
            Mode::Gaming => self.gaming.as_ref(),
            Mode::Turbo => self.turbo.as_ref(),
        }
    }

    pub fn set(&mut self, mode: Mode, lighting: Lighting) {
        *match mode {
            Mode::Quiet => &mut self.quiet,
            Mode::Gaming => &mut self.gaming,
            Mode::Turbo => &mut self.turbo,
        } = Some(lighting);
    }

    /// What the lights show in `mode`.
    pub fn in_use(&self, mode: Mode) -> Option<&Lighting> {
        if self.per_mode { self.get(mode).or(self.all.as_ref()) } else { self.all.as_ref() }
    }

    /// Turning per-mode lighting on gives every mode without its own lighting a copy of the
    /// lighting for all modes, so no mode shows another's.
    pub fn set_per_mode(&mut self, on: bool) {
        if on {
            for mode in Mode::ALL {
                if self.get(mode).is_none()
                    && let Some(all) = self.all.clone()
                {
                    self.set(mode, all);
                }
            }
        }
        self.per_mode = on;
    }

    /// Files from before 2026-12-15 had only per-mode lighting. The same lighting in every mode
    /// that had one becomes the lighting for all modes; different ones turn per-mode on, and a
    /// mode that had none gets a copy of the first.
    fn upgrade(&mut self) {
        if self.per_mode || self.all.is_some() {
            return;
        }
        let present: Vec<Lighting> = Mode::ALL.iter().filter_map(|m| self.get(*m).cloned()).collect();
        let Some(first) = present.first().cloned() else { return };
        if present.iter().all(|l| *l == first) {
            self.all = Some(first);
        } else {
            self.all = Some(first);
            self.set_per_mode(true);
        }
    }
}

/// The keyboard and the light bar, both always set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lighting {
    /// Missing only in files from before 2026-12-15, which allowed "leave unchanged".
    #[serde(default = "off_keyboard")]
    pub keyboard: KeyboardLight,
    #[serde(default = "off_lightbar")]
    pub lightbar: LightbarLight,
}

fn off_keyboard() -> KeyboardLight {
    KeyboardLight::Off
}
fn off_lightbar() -> LightbarLight {
    LightbarLight::Off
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
            KeyboardLight::Colour { brightness, .. } => {
                Brightness::new(brightness).map_err(|e| e.to_string())?;
            }
            KeyboardLight::Effect { brightness, speed, .. } => {
                Brightness::new(brightness).map_err(|e| e.to_string())?;
                Speed::new(speed).map_err(|e| e.to_string())?;
            }
            KeyboardLight::Off => {}
        }
        Ok(())
    }
}

impl Settings {
    /// Reads a settings file's text. An empty file gives the defaults.
    pub fn parse(text: &str) -> Result<Settings, String> {
        let mut s: Settings = toml::from_str(text).map_err(|e| e.message().to_string())?;
        if let Some(l) = &s.lighting.all {
            l.check().map_err(|e| format!("lighting for all modes: {e}"))?;
        }
        for mode in Mode::ALL {
            if let Some(l) = s.lighting.get(mode) {
                l.check().map_err(|e| format!("lighting for {}: {e}", mode.name()))?;
            }
            if let Some(f) = s.fans.get(mode) {
                f.check(mode).map_err(|e| format!("fans in {}: {e}", mode.name()))?;
            }
        }
        s.lighting.upgrade();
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

    /// T-CORE-16: files written before 2026-12-15 kept lighting per mode, with "leave unchanged"
    /// as a gap. Read wrongly, the colours chosen then are lost or a mode shows another's.
    #[test]
    fn old_lighting_files_carry_over() {
        let red = "[lighting.quiet.keyboard]\nkind = \"colour\"\ncolour = \"#FF0000\"\nbrightness = 35\n\n[lighting.quiet.lightbar]\nkind = \"off\"\n";
        let s = Settings::parse(red).unwrap();
        let l = s.lighting.in_use(Mode::Gaming).expect("lighting lost");
        assert!(!s.lighting.per_mode);
        assert_eq!(l.keyboard, KeyboardLight::Colour { colour: Rgb { r: 255, g: 0, b: 0 }, brightness: 35 });
        assert_eq!(l.lightbar, LightbarLight::Off);

        // Different lighting in two modes: kept per mode; the third gets a copy, not nothing.
        let two = format!("{red}[lighting.gaming.keyboard]\nkind = \"off\"\n");
        let s = Settings::parse(&two).unwrap();
        assert!(s.lighting.per_mode);
        assert_eq!(s.lighting.in_use(Mode::Gaming).unwrap().keyboard, KeyboardLight::Off);
        assert_eq!(s.lighting.in_use(Mode::Turbo), s.lighting.in_use(Mode::Quiet));
        assert_eq!(Settings::parse(&s.to_text()).unwrap(), s);
    }
}
