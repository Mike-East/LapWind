//! Keyboard RGB: ITE 8291 rev 0.03 over USB HID. Needs no special rights on Windows.
//! The controller's "save" flag is never set, so nothing is stored in it.

use std::time::Duration;

use crate::{Error, Result, Rgb};

const VID: u16 = 0x048D;
const PID: u16 = 0x6004;
const REVISION: u16 = 0x0003;
const USAGE_PAGE: u16 = 0xFF03;

const ROWS: u8 = 6;
const COLS: usize = 21;
const ROW_REPORT: usize = 65;
// Byte 0 is the report ID and byte 1 is padding.
const BLUE: usize = 2;
const GREEN: usize = BLUE + COLS;
const RED: usize = GREEN + COLS;

const CMD_EFFECT: u8 = 0x08;
const CMD_BRIGHTNESS: u8 = 0x09;
const CMD_ROW: u8 = 0x16;
const CMD_GET_EFFECT: u8 = 0x88;
const EFFECT_PER_KEY: u8 = 0x33;
const NO_SAVE: u8 = 0;
/// Writes tried before giving up.
const ATTEMPTS: usize = 3;
/// Pauses that give the controller time to act on a command before the next one.
const AFTER_EFFECT: Duration = Duration::from_millis(30);
const BETWEEN_REPORTS: Duration = Duration::from_millis(3);
const BEFORE_CHECK: Duration = Duration::from_millis(20);

fn pause(d: Duration) {
    if !cfg!(test) {
        std::thread::sleep(d);
    }
}

/// 0-50.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Brightness(u8);
impl Brightness {
    pub const MAX: u8 = 50;
    pub fn new(v: u8) -> Result<Brightness> {
        check("brightness", v, Self::MAX).map(Brightness)
    }
}

/// 0-10.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Speed(u8);
impl Speed {
    pub const MAX: u8 = 10;
    pub fn new(v: u8) -> Result<Speed> {
        check("speed", v, Self::MAX).map(Speed)
    }
}

fn check(what: &'static str, got: u8, max: u8) -> Result<u8> {
    if got <= max { Ok(got) } else { Err(Error::OutOfRange { what, max, got }) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum Effect {
    Static = 0x01,
    Breathing = 0x02,
    Wave = 0x03,
    Reactive = 0x04,
    Rainbow = 0x05,
    Ripple = 0x06,
    Marquee = 0x09,
    Raindrop = 0x0A,
    Aurora = 0x0E,
    Fireworks = 0x11,
}

impl Effect {
    fn uses_colour(self) -> bool {
        !matches!(self, Effect::Wave | Effect::Rainbow | Effect::Marquee)
    }
}

/// The controller's built-in palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum PaletteColour {
    Red = 1,
    Orange = 2,
    Yellow = 3,
    Green = 4,
    Blue = 5,
    Teal = 6,
    Purple = 7,
    Random = 8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum Direction {
    Right = 1,
    Left = 2,
    Up = 3,
    Down = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
    pub on: bool,
    pub effect: u8,
    pub speed: u8,
    pub brightness: u8,
    pub raw: [u8; 8],
}

trait HidPort {
    fn send(&self, report: &[u8; 9]) -> Result<()>;
    fn get(&self) -> Result<[u8; 9]>;
    fn output(&self, report: &[u8; ROW_REPORT]) -> Result<()>;
}

fn hid_error(e: hidapi::HidError) -> Error {
    Error::Platform(format!("keyboard: {e}"))
}

impl HidPort for hidapi::HidDevice {
    fn send(&self, report: &[u8; 9]) -> Result<()> {
        self.send_feature_report(report).map_err(hid_error)
    }
    fn get(&self) -> Result<[u8; 9]> {
        let mut buf = [0u8; 9];
        self.get_feature_report(&mut buf).map_err(hid_error)?;
        Ok(buf)
    }
    fn output(&self, report: &[u8; ROW_REPORT]) -> Result<()> {
        self.write(report).map(drop).map_err(hid_error)
    }
}

pub struct Keyboard {
    port: Box<dyn HidPort>,
}

impl Keyboard {
    pub fn open() -> Result<Keyboard> {
        let api = hidapi::HidApi::new().map_err(hid_error)?;
        let info = api
            .device_list()
            .find(|d| {
                d.vendor_id() == VID
                    && d.product_id() == PID
                    && d.release_number() == REVISION
                    && d.usage_page() == USAGE_PAGE
            })
            .ok_or(Error::KeyboardNotFound)?;
        let device = info.open_device(&api).map_err(hid_error)?;
        Ok(Keyboard { port: Box::new(device) })
    }

    fn command(&self, bytes: &[u8]) -> Result<()> {
        let mut report = [0u8; 9];
        report[1..=bytes.len()].copy_from_slice(bytes);
        self.port.send(&report)
    }

    pub fn state(&self) -> Result<State> {
        self.command(&[CMD_GET_EFFECT])?;
        let reply = self.port.get()?;
        let mut raw = [0u8; 8];
        raw.copy_from_slice(&reply[1..]);
        if raw[0] != CMD_GET_EFFECT {
            return Err(Error::KeyboardReply(raw));
        }
        Ok(State { on: raw[1] == 0x02, effect: raw[2], speed: raw[3], brightness: raw[4], raw })
    }

    pub fn off(&self) -> Result<()> {
        self.command(&[CMD_EFFECT, 0x01])
    }

    pub fn set_brightness(&self, b: Brightness) -> Result<()> {
        self.command(&[CMD_BRIGHTNESS, 0x02, b.0])
    }

    /// One colour on every key.
    pub fn solid(&self, colour: Rgb, b: Brightness) -> Result<()> {
        let report = row_report(&[colour; COLS]);
        self.confirmed(EFFECT_PER_KEY, b, || {
            self.command(&[CMD_EFFECT, 0x02, EFFECT_PER_KEY, 0, b.0, 0, 0, NO_SAVE])?;
            pause(AFTER_EFFECT);
            for row in 0..ROWS {
                self.command(&[CMD_ROW, 0, row])?;
                pause(BETWEEN_REPORTS);
                self.port.output(&report)?;
                pause(BETWEEN_REPORTS);
            }
            Ok(())
        })
    }

    /// Sends, then reads back the effect and brightness, sending again (up to [`ATTEMPTS`] in
    /// all) until the controller shows them: it drops some writes that come too close together.
    fn confirmed(&self, effect: u8, b: Brightness, send: impl Fn() -> Result<()>) -> Result<()> {
        let mut last = None;
        for _ in 0..ATTEMPTS {
            send()?;
            pause(BEFORE_CHECK);
            match self.state() {
                // What the controller reports for per-key colour is not yet recorded, so only the
                // built-in effects are checked by number.
                Ok(s) if s.on && s.brightness == b.0 && (effect == EFFECT_PER_KEY || s.effect == effect) => {
                    return Ok(());
                }
                Ok(s) => last = Some(s.raw),
                Err(_) => {}
            }
        }
        Err(Error::Platform(format!(
            "keyboard: the setting did not take after {ATTEMPTS} tries (controller reports {last:02X?})"
        )))
    }

    /// Colour and direction are ignored by effects that do not use them.
    pub fn effect(&self, e: Effect, s: Speed, b: Brightness, c: PaletteColour, d: Direction) -> Result<()> {
        let colour = if e.uses_colour() { c as u8 } else { 0 };
        let direction = if e == Effect::Wave { d as u8 } else { 0 };
        self.confirmed(e as u8, b, || {
            self.command(&[CMD_EFFECT, 0x02, e as u8, s.0, b.0, colour, direction, NO_SAVE])
        })
    }
}

fn row_report(keys: &[Rgb; COLS]) -> [u8; ROW_REPORT] {
    let mut r = [0u8; ROW_REPORT];
    for (i, k) in keys.iter().enumerate() {
        r[BLUE + i] = k.b;
        r[GREEN + i] = k.g;
        r[RED + i] = k.r;
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    #[derive(Clone, Default)]
    struct Mock(Rc<RefCell<Vec<Vec<u8>>>>, [u8; 9]);
    impl HidPort for Mock {
        fn send(&self, r: &[u8; 9]) -> Result<()> {
            self.0.borrow_mut().push(r.to_vec());
            Ok(())
        }
        fn get(&self) -> Result<[u8; 9]> {
            Ok(self.1)
        }
        fn output(&self, r: &[u8; ROW_REPORT]) -> Result<()> {
            self.0.borrow_mut().push(r.to_vec());
            Ok(())
        }
    }
    fn keyboard(m: &Mock) -> Keyboard {
        Keyboard { port: Box::new(m.clone()) }
    }

    /// T-CORE-11: setting the controller's save flag would write its flash memory on every
    /// lighting change and wear it out.
    #[test]
    fn never_sets_the_save_flag() {
        // The controller confirms: on, static effect, brightness 22.
        let m = Mock(Rc::default(), [0, CMD_GET_EFFECT, 0x02, 0x01, 5, 22, 8, 0, 0]);
        let k = keyboard(&m);
        let b = Brightness::new(22).unwrap();
        k.effect(Effect::Static, Speed::new(5).unwrap(), b, PaletteColour::Random, Direction::Right).unwrap();
        k.solid(Rgb { r: 0, g: 255, b: 0 }, b).unwrap();
        let sent = m.0.borrow();
        let effect_commands: Vec<_> = sent.iter().filter(|r| r.len() == 9 && r[1] == CMD_EFFECT).collect();
        assert_eq!(effect_commands.len(), 2);
        assert!(effect_commands.iter().all(|r| r[8] == NO_SAVE));
        assert_eq!(sent[0], [0, 0x08, 0x02, 0x01, 5, 22, 8, 0, 0]);
    }

    /// T-CORE-15: a write the keyboard drops would leave the old lighting on with no sign of it
    /// (seen 2026-12-15: settings needed several tries).
    #[test]
    fn resends_until_the_keyboard_confirms_then_reports() {
        // Always reports brightness 10, never the 22 asked for.
        let m = Mock(Rc::default(), [0, CMD_GET_EFFECT, 0x02, 0x01, 5, 10, 8, 0, 0]);
        let k = keyboard(&m);
        let b = Brightness::new(22).unwrap();
        assert!(k.solid(Rgb { r: 255, g: 0, b: 0 }, b).is_err());
        let sent = m.0.borrow();
        let effects = sent.iter().filter(|r| r.len() == 9 && r[1] == CMD_EFFECT).count();
        let rows = sent.iter().filter(|r| r.len() == ROW_REPORT).count();
        assert_eq!((effects, rows), (ATTEMPTS, ATTEMPTS * usize::from(ROWS)));
    }
}
