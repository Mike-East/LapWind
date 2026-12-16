//! Fan modes and handing control back to the firmware.

use serde::{Deserialize, Serialize};

use crate::{
    Result,
    ec::{Cleared, ControlBit, Ec, EcWrite, FanMode, ReadReg},
};

/// Lapwind's fan modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// The mode light's low setting (controller value 0xA0).
    #[default]
    Quiet,
    /// The mode light's middle setting (0x00).
    Gaming,
    /// Both fans at 100%, with the mode light's high setting (0x50, pending hardware test T-HW-08).
    /// No curve.
    Turbo,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Quiet, Mode::Gaming, Mode::Turbo];

    pub fn fan_mode(self) -> FanMode {
        match self {
            Mode::Quiet => FanMode::UserHigh,
            Mode::Gaming => FanMode::Normal,
            Mode::Turbo => FanMode::TurboBoost,
        }
    }

    /// The mode a controller value stands for. The firmware's own turbo (0x10, the high light,
    /// where the mode button goes from Quiet) and boost (0x40, full speed) both mean Turbo.
    pub fn from_fan_mode(m: FanMode) -> Mode {
        match m {
            FanMode::UserHigh => Mode::Quiet,
            FanMode::Normal => Mode::Gaming,
            FanMode::Turbo | FanMode::Boost | FanMode::TurboBoost => Mode::Turbo,
        }
    }

    /// The mode after this one when the laptop's mode button is pressed: high, middle, low, high.
    pub fn button_next(self) -> Mode {
        match self {
            Mode::Turbo => Mode::Gaming,
            Mode::Gaming => Mode::Quiet,
            Mode::Quiet => Mode::Turbo,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::Quiet => "Quiet",
            Mode::Gaming => "Gaming",
            Mode::Turbo => "Turbo",
        }
    }
}

impl std::str::FromStr for Mode {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Mode, String> {
        Mode::ALL
            .into_iter()
            .find(|m| m.name().eq_ignore_ascii_case(s))
            .ok_or_else(|| format!("unknown mode '{s}': use quiet, gaming or turbo"))
    }
}

/// Sets the controller's fan mode, checking that it took.
pub fn set_mode(ec: &Ec, mode: FanMode) -> Result<()> {
    ec.write(EcWrite::FanMode(mode))
}

/// Switches custom curves off and clears the other known control bits, in the order tested in
/// hardware test 6: curves, separate tables, manual bit. Every other bit is kept. Returns how
/// many bits were set before.
pub fn firmware_automatic(ec: &Ec) -> Result<usize> {
    let mut cleared = 0;
    for bit in [ControlBit::Curves, ControlBit::Split, ControlBit::Manual] {
        let now = ec.read(bit.register())?;
        if bit.is_set(now) {
            ec.write(EcWrite::ClearControlBit(Cleared::new(bit, now)))?;
            cleared += 1;
        }
    }
    Ok(cleared)
}

/// Whether the firmware is currently following custom fan tables.
pub fn curves_on(ec: &Ec) -> Result<bool> {
    Ok(ControlBit::Curves.is_set(ec.read(ReadReg::FanCurves)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ec::fake::FakeController;

    /// T-CORE-12: handing back to the firmware must clear only the three known bits. The other
    /// bits of these registers have unknown meanings.
    #[test]
    fn hand_back_clears_only_the_known_bits() {
        let f = FakeController::new(&[(0x741, 0xFF), (0x7C5, 0xFF), (0x7C6, 0xFF), (0x751, 0x10)]);
        let ec = f.ec().unwrap();
        assert_eq!(firmware_automatic(&ec).unwrap(), 3);
        assert_eq!(f.writes(), [(0x7C6, 0xFB), (0x7C5, 0x7F), (0x741, 0xFE)]);

        // Already handed back: nothing is written.
        let f = FakeController::new(&[(0x741, 0x02), (0x7C5, 0x40)]);
        assert_eq!(firmware_automatic(&f.ec().unwrap()).unwrap(), 0);
        assert!(f.writes().is_empty());
    }
}
