//! Embedded controller access.
//!
//! Callers can only write an [`EcWrite`]. Its variants cover the light bar, the fan mode (three
//! known values only), the three known fan control bits, and the fan tables (`0xF00`-`0xF5F`,
//! only as built from a checked curve inside this crate). There is no variant for power or
//! battery registers, so a write to one of those does not compile.

use crate::{Error, Result};

#[cfg(any(test, feature = "fake"))]
pub mod fake;

pub const PROJECT_GK7NXXR: u8 = 0x10;

/// Registers that may be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum ReadReg {
    CpuTemp = 0x43E,
    GpuTemp = 0x44F,
    Fan1High = 0x464,
    Fan1Low = 0x465,
    Fan2High = 0x46C,
    Fan2Low = 0x46D,
    ProjectId = 0x740,
    FanManual = 0x741,
    LightbarControl = 0x748,
    LightbarRed = 0x749,
    LightbarGreen = 0x74A,
    LightbarBlue = 0x74B,
    FanMode = 0x751,
    Fan1Duty = 0x75B,
    Fan2Duty = 0x75C,
    FanSplit = 0x7C5,
    FanCurves = 0x7C6,
    CurveSupport = 0x78E,
}

/// Light bar brightness for one channel, 0-36.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level(u8);

impl Level {
    /// The lowest maximum used by the Linux drivers for this family.
    pub const MAX: u8 = 36;

    /// Scales an 8-bit channel. Any non-zero input stays visible.
    pub fn from_channel(c: u8) -> Level {
        let scaled = (u16::from(c) * u16::from(Self::MAX) + 127) / 255;
        Level(if c > 0 { scaled.max(1) as u8 } else { 0 })
    }
    pub fn get(self) -> u8 {
        self.0
    }
}

/// Light bar control byte. Always derived from the current one, so unrelated bits are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Control(u8);

impl Control {
    const APP: u8 = 0x01;
    const OFF: u8 = 0x04;
    const RAINBOW: u8 = 0x80;

    pub fn solid(current: u8) -> Control {
        Control((current | Self::APP) & !(Self::OFF | Self::RAINBOW))
    }
    pub fn rainbow(current: u8) -> Control {
        Control((current | Self::APP | Self::RAINBOW) & !Self::OFF)
    }
    pub fn off(current: u8) -> Control {
        Control(current | Self::APP | Self::OFF)
    }
    pub fn is_off(raw: u8) -> bool {
        raw & Self::OFF != 0
    }
    pub fn is_rainbow(raw: u8) -> bool {
        raw & Self::RAINBOW != 0
    }
}

/// The controller's fan mode register (`0x751`). Bits as the Linux uniwill driver names them: 0x10
/// turbo, 0x20 high, 0x40 boost, 0x80 user. The laptop's mode button cycles 0x10, 0x00, 0xA0
/// (seen 2026-12-15), and its mode light shows them as high, middle and low (user's report,
/// 2026-12-15). Boost is separate: both fans at full speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FanMode {
    /// Middle on the mode light; also what Lapwind hands back when it stops.
    Normal = 0x00,
    /// Low on the mode light.
    UserHigh = 0xA0,
    /// High on the mode light.
    Turbo = 0x10,
    /// Both fans at full speed.
    Boost = 0x40,
    /// Turbo and boost bits together: hoped to give both fans at full speed with the high light
    /// (hardware test T-HW-08). Lapwind's Turbo.
    TurboBoost = 0x50,
}

impl FanMode {
    pub fn from_raw(raw: u8) -> Option<FanMode> {
        [FanMode::Normal, FanMode::UserHigh, FanMode::Turbo, FanMode::Boost, FanMode::TurboBoost]
            .into_iter()
            .find(|m| *m as u8 == raw)
    }
}

/// The fan control bits Lapwind knows about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlBit {
    /// `0x7C6` bit 2: the firmware follows the custom fan tables.
    Curves,
    /// `0x7C5` bit 7: separate tables for the CPU and GPU fans.
    Split,
    /// `0x741` bit 0: needed for the fan tables to take effect.
    Manual,
}

impl ControlBit {
    fn place(self) -> (ReadReg, u8) {
        match self {
            ControlBit::Curves => (ReadReg::FanCurves, 0x04),
            ControlBit::Split => (ReadReg::FanSplit, 0x80),
            ControlBit::Manual => (ReadReg::FanManual, 0x01),
        }
    }
    pub fn register(self) -> ReadReg {
        self.place().0
    }
    pub fn is_set(self, raw: u8) -> bool {
        raw & self.place().1 != 0
    }
}

/// A control register value with one known bit cleared and every other bit as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cleared {
    bit: ControlBit,
    value: u8,
}

impl Cleared {
    pub(crate) fn new(bit: ControlBit, current: u8) -> Cleared {
        Cleared { bit, value: current & !bit.place().1 }
    }
}

/// A control register value with one known bit set and every other bit as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Set {
    bit: ControlBit,
    value: u8,
}

impl Set {
    pub(crate) fn new(bit: ControlBit, current: u8) -> Set {
        Set { bit, value: current | bit.place().1 }
    }
}

/// First address of the fan tables: 96 bytes, fan 1 then fan 2, each 16 upper temperatures,
/// 16 lower temperatures and 16 duties (0-200).
pub const TABLE_BASE: u16 = 0xF00;
pub const TABLE_LEN: usize = 96;

/// One fan table byte. Made only by the `curve` module, from a checked table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableByte {
    index: u8,
    value: u8,
}

impl TableByte {
    pub(crate) fn new(index: usize, value: u8) -> TableByte {
        assert!(index < TABLE_LEN, "fan table index {index} out of range");
        TableByte { index: index as u8, value }
    }
}

/// Every write this software can make.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EcWrite {
    LightbarControl(Control),
    LightbarRed(Level),
    LightbarGreen(Level),
    LightbarBlue(Level),
    FanMode(FanMode),
    ClearControlBit(Cleared),
    SetControlBit(Set),
    Table(TableByte),
}

impl EcWrite {
    fn target(self) -> (u16, u8) {
        let (reg, value) = match self {
            EcWrite::LightbarControl(c) => (ReadReg::LightbarControl, c.0),
            EcWrite::LightbarRed(l) => (ReadReg::LightbarRed, l.0),
            EcWrite::LightbarGreen(l) => (ReadReg::LightbarGreen, l.0),
            EcWrite::LightbarBlue(l) => (ReadReg::LightbarBlue, l.0),
            EcWrite::FanMode(m) => (ReadReg::FanMode, m as u8),
            EcWrite::ClearControlBit(c) => (c.bit.register(), c.value),
            EcWrite::SetControlBit(s) => (s.bit.register(), s.value),
            EcWrite::Table(t) => return (TABLE_BASE + u16::from(t.index), t.value),
        };
        (reg as u16, value)
    }
}

/// Raw transport. Private to this crate so nothing outside can bypass [`Ec`]: other crates get
/// an [`Ec`] only from [`Ec::open`] or, in tests, from the `fake` module's `FakeController`.
pub(crate) trait RawPort {
    fn read(&self, addr: u16) -> Result<u8>;
    fn write(&self, addr: u16, value: u8) -> Result<()>;
}

pub struct Ec {
    port: Box<dyn RawPort>,
}

impl Ec {
    /// Connects, and refuses to continue on any other laptop model.
    pub fn open() -> Result<Ec> {
        #[cfg(windows)]
        return Ec::with_port(Box::new(crate::ec_windows::WmiPort::open()?));
        #[cfg(not(windows))]
        Err(Error::Unsupported("embedded controller access"))
    }

    #[cfg_attr(not(any(windows, test, feature = "fake")), allow(dead_code))]
    pub(crate) fn with_port(port: Box<dyn RawPort>) -> Result<Ec> {
        let ec = Ec { port };
        match ec.read(ReadReg::ProjectId)? {
            PROJECT_GK7NXXR => Ok(ec),
            other => Err(Error::WrongModel(other)),
        }
    }

    pub fn read(&self, reg: ReadReg) -> Result<u8> {
        self.port.read(reg as u16)
    }

    /// Reads one fan table byte, 0-95.
    pub fn read_table(&self, index: usize) -> Result<u8> {
        assert!(index < TABLE_LEN, "fan table index {index} out of range");
        self.port.read(TABLE_BASE + index as u16)
    }

    /// Reads a two-byte value, repeating if the high byte changed in between.
    pub fn read_u16(&self, high: ReadReg, low: ReadReg) -> Result<u16> {
        let mut hi = self.read(high)?;
        for _ in 0..4 {
            let lo = self.read(low)?;
            let again = self.read(high)?;
            if again == hi {
                return Ok(u16::from_be_bytes([hi, lo]));
            }
            hi = again;
        }
        Err(Error::Unstable(high as u16))
    }

    /// Writes, then reads back to check the value was accepted.
    pub fn write(&self, write: EcWrite) -> Result<()> {
        let (addr, value) = write.target();
        self.port.write(addr, value)?;
        let got = self.port.read(addr)?;
        if got != value {
            return Err(Error::NotApplied { reg: addr, wrote: value, got });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{fake::FakeController, *};

    /// T-CORE-06: on another model the same registers may mean something else.
    #[test]
    fn refuses_other_models_without_writing() {
        let f = FakeController::new(&[(0x740, 0x11)]);
        assert!(matches!(f.ec(), Err(Error::WrongModel(0x11))));
        assert!(f.writes().is_empty());
    }

    /// T-CORE-07: the light bar must never be driven past the drivers' maximum.
    #[test]
    fn levels_never_exceed_the_limit() {
        for c in 0..=255u8 {
            let l = Level::from_channel(c).get();
            assert!(l <= Level::MAX);
            assert_eq!(l == 0, c == 0);
        }
        assert_eq!(Level::from_channel(255).get(), 36);
    }

    /// T-CORE-08: a write the controller ignored must be reported, not taken as done.
    #[test]
    fn detects_a_write_that_did_not_stick() {
        let f = FakeController::new(&[]);
        let ec = f.ec().unwrap();
        f.ignore_writes(true);
        let err = ec.write(EcWrite::LightbarRed(Level::from_channel(255))).unwrap_err();
        assert!(matches!(err, Error::NotApplied { reg: 0x749, wrote: 36, got: 0 }));
    }
}
