//! Safety rules that no setting can override. Pure logic: fed one reading per control-loop tick
//! (about one a second), it says what the fans must do.

use serde::{Deserialize, Serialize};

/// Full speed when either chip reads this or more on two readings in a row.
pub const FULL_SPEED_AT_C: u8 = 90;
/// Full speed ends once both chips read this or less ...
pub const RELEASE_AT_C: u8 = 80;
/// ... on this many readings in a row.
pub const RELEASE_READINGS: u32 = 10;
/// Readings outside this range are treated as failed (the controller reports 0 for a missing
/// sensor; neither chip runs above about 105 C).
pub const PLAUSIBLE_C: std::ops::RangeInclusive<u8> = 10..=110;
/// Failed readings in a row before the fans go to full speed ...
pub const BAD_TO_FULL_SPEED: u32 = 2;
/// ... and before Lapwind stops forcing them and leaves the firmware in charge.
pub const BAD_TO_FIRMWARE: u32 = 60;
/// A fan asked for at least this speed (percent) ...
pub const STALL_PERCENT: u8 = 30;
/// ... reading below this (rpm) ...
pub const STALL_RPM: u16 = 500;
/// ... this many times in a row is stalled. A stopped fan takes about 15 s to spin up.
pub const STALL_READINGS: u32 = 20;
/// A stall ends once every fan reads at least this, ten times in a row.
pub const RUNNING_RPM: u16 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// A chip reached [`FULL_SPEED_AT_C`].
    Overheat,
    /// Temperatures could not be read, or made no sense.
    BadReadings,
    /// A fan far slower than asked.
    FanStalled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "state", content = "reason")]
pub enum Verdict {
    /// The chosen mode applies.
    #[default]
    Normal,
    /// Both fans at full speed, whatever the mode.
    FullSpeed(Reason),
    /// Readings have failed for a long time: the firmware is left in charge in the chosen mode.
    FirmwareOnly(Reason),
}

#[derive(Debug, Default)]
pub struct SafetyRules {
    verdict: Verdict,
    hot: u32,
    cool: u32,
    bad: u32,
    slow: [u32; 2],
    running: u32,
    stalled: bool,
}

impl SafetyRules {
    pub fn verdict(&self) -> Verdict {
        self.verdict
    }

    /// The fans' speeds (rpm) and the speeds asked of them (percent), before each [`update`].
    ///
    /// [`update`]: SafetyRules::update
    pub fn fans(&mut self, fans: [(u16, u8); 2]) {
        for (slow, (rpm, pct)) in self.slow.iter_mut().zip(fans) {
            *slow = if pct >= STALL_PERCENT && rpm < STALL_RPM { *slow + 1 } else { 0 };
        }
        if self.slow.iter().any(|&s| s >= STALL_READINGS) {
            self.stalled = true;
        }
        self.running = if fans.iter().all(|f| f.0 >= RUNNING_RPM) { self.running + 1 } else { 0 };
        if self.stalled && self.running >= RELEASE_READINGS {
            self.stalled = false;
        }
    }

    /// One reading: `Some((cpu, gpu))` in C, or `None` if it could not be read.
    pub fn update(&mut self, reading: Option<(u8, u8)>) -> Verdict {
        let plausible = reading.filter(|(c, g)| PLAUSIBLE_C.contains(c) && PLAUSIBLE_C.contains(g));
        let Some((cpu, gpu)) = plausible else {
            self.bad += 1;
            self.hot = 0;
            self.cool = 0;
            if self.bad >= BAD_TO_FIRMWARE {
                self.verdict = Verdict::FirmwareOnly(Reason::BadReadings);
            } else if self.bad >= BAD_TO_FULL_SPEED && self.verdict == Verdict::Normal {
                self.verdict = Verdict::FullSpeed(Reason::BadReadings);
            }
            return self.verdict;
        };
        self.bad = 0;

        // The raw reading, not an average, but two in a row: the CPU reading can jump 20-30 C
        // within seconds under a sudden load.
        if cpu.max(gpu) >= FULL_SPEED_AT_C {
            self.hot += 1;
        } else {
            self.hot = 0;
        }
        if self.hot >= 2 {
            self.cool = 0;
            self.verdict = Verdict::FullSpeed(Reason::Overheat);
            return self.verdict;
        }
        if self.stalled {
            self.cool = 0;
            if !matches!(self.verdict, Verdict::FullSpeed(_)) {
                self.verdict = Verdict::FullSpeed(Reason::FanStalled);
            }
            return self.verdict;
        }

        // A stall that has ended: both fans have turned for ten readings already.
        if self.verdict == Verdict::FullSpeed(Reason::FanStalled) && cpu.max(gpu) <= RELEASE_AT_C {
            self.cool = 0;
            self.verdict = Verdict::Normal;
            return self.verdict;
        }
        self.verdict = match self.verdict {
            Verdict::FullSpeed(reason) => {
                if cpu.max(gpu) <= RELEASE_AT_C {
                    self.cool += 1;
                } else {
                    self.cool = 0;
                }
                if self.cool >= RELEASE_READINGS {
                    self.cool = 0;
                    Verdict::Normal
                } else {
                    Verdict::FullSpeed(reason)
                }
            }
            Verdict::FirmwareOnly(_) | Verdict::Normal => Verdict::Normal,
        };
        self.verdict
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replay(rules: &mut SafetyRules, readings: &[Option<(u8, u8)>]) -> Vec<Verdict> {
        readings.iter().map(|r| rules.update(*r)).collect()
    }
    fn temps(cpu: &[u8], gpu: u8) -> Vec<Option<(u8, u8)>> {
        cpu.iter().map(|&c| Some((c, gpu))).collect()
    }
    const FULL: Verdict = Verdict::FullSpeed(Reason::Overheat);

    /// T-CORE-03: the 90 C rule must catch a real overheat, ignore a one-reading spike, and not
    /// fire at the temperatures seen in normal testing.
    #[test]
    fn replayed_readings() {
        // Test 2, 2026-12-15 02:19:55-02:20:03: a sudden CPU load took the CPU from 58 to 90 C
        // in 6 s (the test stopped at the first 90). The 91 after it is assumed, not recorded.
        let mut r = SafetyRules::default();
        let v = replay(&mut r, &temps(&[58, 58, 58, 65, 87, 90, 91], 54));
        assert_eq!(v[..6], [Verdict::Normal; 6]);
        assert_eq!(v[6], FULL);

        // Cooling at full speed, from the same test (84 ... 63 C): full speed holds until both
        // chips have read 80 C or less ten times in a row.
        let v = replay(&mut r, &temps(&[84, 79, 78, 76, 72, 70, 67, 65, 64, 63], 54));
        assert_eq!(v, [FULL; 10]);
        assert_eq!(r.update(Some((63, 52))), Verdict::Normal);

        // A rise back above 80 C restarts the count.
        let mut r = SafetyRules::default();
        replay(&mut r, &temps(&[90, 90], 50));
        let v = replay(&mut r, &temps(&[79, 79, 79, 79, 79, 82, 79, 79, 79, 79, 79, 79, 79, 79, 79, 79], 50));
        assert_eq!(v[..15], [FULL; 15]);
        assert_eq!(v[15], Verdict::Normal);

        // One spiking reading is ignored.
        let mut r = SafetyRules::default();
        assert_eq!(replay(&mut r, &temps(&[62, 93, 64, 61], 50)), [Verdict::Normal; 4]);

        // The hottest minute of test 3 (CPU up to 86 C, GPU 74 C under load) never fires.
        let test3 = [
            (75, 70),
            (74, 71),
            (74, 71),
            (77, 71),
            (77, 71),
            (76, 72),
            (75, 72),
            (77, 72),
            (78, 72),
            (77, 72),
            (77, 72),
            (76, 73),
            (79, 73),
            (79, 73),
            (78, 73),
            (77, 73),
            (77, 73),
            (77, 74),
            (81, 74),
            (86, 74),
        ];
        let mut r = SafetyRules::default();
        assert!(test3.iter().all(|t| r.update(Some(*t)) == Verdict::Normal));

        // The GPU counts the same as the CPU.
        let mut r = SafetyRules::default();
        assert_eq!(replay(&mut r, &[Some((60, 89)), Some((60, 90)), Some((60, 90))])[2], FULL);
    }

    /// T-CORE-03 (second half): readings that fail or make no sense.
    #[test]
    fn failed_readings() {
        let bad = Verdict::FullSpeed(Reason::BadReadings);
        let mut r = SafetyRules::default();
        // One failure changes nothing; two in a row mean full speed. 0 and 255 count as failures.
        assert_eq!(r.update(None), Verdict::Normal);
        assert_eq!(r.update(Some((60, 50))), Verdict::Normal);
        assert_eq!(r.update(Some((0, 50))), Verdict::Normal);
        assert_eq!(r.update(Some((60, 255))), bad);
        // A minute of failures: the firmware is left in charge.
        let v = replay(&mut r, &[None; 58]);
        assert_eq!(v[57], Verdict::FirmwareOnly(Reason::BadReadings));
        assert!(v[..57].iter().all(|x| *x == bad));
        // Good readings again: back to normal at once if cool ...
        assert_eq!(r.update(Some((60, 50))), Verdict::Normal);
        // ... while full speed for bad readings ends only once cool, like an overheat.
        replay(&mut r, &[None, None]);
        assert_eq!(r.update(Some((60, 50))), bad);
        // An overheat during failures keeps its reason.
        let mut r = SafetyRules::default();
        replay(&mut r, &temps(&[91, 91], 50));
        assert_eq!(replay(&mut r, &[None, None, None]), [FULL; 3]);
    }

    /// T-CORE-14: a fan that stays far slower than asked must bring full speed (on both fans),
    /// but a fan spinning up from a stop must not.
    #[test]
    fn stalled_fan() {
        let stalled = Verdict::FullSpeed(Reason::FanStalled);
        let mut r = SafetyRules::default();
        // Fan 2 restarting after a stop (test 6): asked for 0% while stopped, then spinning up
        // for 15 s at 40%. Not a stall.
        for i in 0..30 {
            let fan2 = if i < 10 {
                (0, 0)
            } else if i < 25 {
                (300, 40)
            } else {
                (1800, 40)
            };
            r.fans([(2400, 40), fan2]);
            assert_eq!(r.update(Some((60, 55))), Verdict::Normal, "reading {i}");
        }
        // Asked for 40% and not turning for 20 readings: full speed.
        let v: Vec<_> = (0..20)
            .map(|_| {
                r.fans([(2400, 40), (0, 40)]);
                r.update(Some((60, 55)))
            })
            .collect();
        assert!(v[..19].iter().all(|x| *x == Verdict::Normal));
        assert_eq!(v[19], stalled);
        // Still stalled at full speed: stays.
        for _ in 0..30 {
            r.fans([(5100, 100), (0, 100)]);
            assert_eq!(r.update(Some((60, 55))), stalled);
        }
        // Turning again for ten readings, chips cool: full speed ends.
        let v: Vec<_> = (0..20)
            .map(|_| {
                r.fans([(5100, 100), (4700, 100)]);
                r.update(Some((60, 55)))
            })
            .collect();
        assert!(v[..9].iter().all(|x| *x == stalled));
        assert!(v[9..].iter().all(|x| *x == Verdict::Normal));
    }
}
