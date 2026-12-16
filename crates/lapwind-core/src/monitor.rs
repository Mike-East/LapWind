//! Temperatures and fans. Read-only.

use crate::{
    Result,
    ec::{Ec, ReadReg},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fan {
    /// As reported by the controller; not yet checked against an independent measurement.
    pub rpm: u16,
    pub duty_percent: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot {
    pub cpu_c: u8,
    pub gpu_c: u8,
    pub fans: [Fan; 2],
    pub mode_raw: u8,
}

impl Snapshot {
    pub fn read(ec: &Ec) -> Result<Snapshot> {
        let fan = |high, low, duty| -> Result<Fan> {
            Ok(Fan { rpm: ec.read_u16(high, low)?, duty_percent: duty_percent(ec.read(duty)?) })
        };
        Ok(Snapshot {
            cpu_c: ec.read(ReadReg::CpuTemp)?,
            gpu_c: ec.read(ReadReg::GpuTemp)?,
            fans: [
                fan(ReadReg::Fan1High, ReadReg::Fan1Low, ReadReg::Fan1Duty)?,
                fan(ReadReg::Fan2High, ReadReg::Fan2Low, ReadReg::Fan2Duty)?,
            ],
            mode_raw: ec.read(ReadReg::FanMode)?,
        })
    }

    /// As [`Snapshot::read`], but stops between reads once `stop` says so, and then returns
    /// `None`: a waiting command need not sit through a whole round (9 reads, about 1.4 s).
    pub fn read_unless(ec: &Ec, stop: &dyn Fn() -> bool) -> Result<Option<Snapshot>> {
        macro_rules! next {
            ($e:expr) => {{
                if stop() {
                    return Ok(None);
                }
                $e?
            }};
        }
        let cpu_c = next!(ec.read(ReadReg::CpuTemp));
        let gpu_c = next!(ec.read(ReadReg::GpuTemp));
        let mut fans = [Fan { rpm: 0, duty_percent: 0 }; 2];
        for (f, (high, low, duty)) in [
            (ReadReg::Fan1High, ReadReg::Fan1Low, ReadReg::Fan1Duty),
            (ReadReg::Fan2High, ReadReg::Fan2Low, ReadReg::Fan2Duty),
        ]
        .into_iter()
        .enumerate()
        {
            fans[f].rpm = next!(ec.read_u16(high, low));
            fans[f].duty_percent = duty_percent(next!(ec.read(duty)));
        }
        let mode_raw = next!(ec.read(ReadReg::FanMode));
        Ok(Some(Snapshot { cpu_c, gpu_c, fans, mode_raw }))
    }

    pub fn mode(&self) -> &'static str {
        match self.mode_raw {
            m if m & 0x40 != 0 => "full-speed boost",
            m if m & 0x80 != 0 => "user",
            m if m & 0x10 != 0 => "turbo",
            0 => "normal",
            _ => "unknown",
        }
    }
}

/// The controller counts duty from 0 to 200.
fn duty_percent(raw: u8) -> u8 {
    raw.min(200).div_ceil(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ec::fake::FakeController;

    /// T-CORE-09: safety rules acting on misread temperatures or fan speeds.
    #[test]
    fn decodes_the_recorded_readings() {
        let f = FakeController::new(&[
            (0x43E, 58),
            (0x44F, 51),
            (0x464, 0x07),
            (0x465, 0x1B),
            (0x46C, 0x06),
            (0x46D, 0xCF),
            (0x75B, 60),
            (0x75C, 60),
            (0x751, 0x10),
        ]);
        let s = Snapshot::read(&f.ec().unwrap()).unwrap();
        assert_eq!((s.cpu_c, s.gpu_c, s.mode()), (58, 51, "turbo"));
        assert_eq!(s.fans, [Fan { rpm: 1819, duty_percent: 30 }, Fan { rpm: 1743, duty_percent: 30 }]);
        assert!(f.writes().is_empty());
    }
}
