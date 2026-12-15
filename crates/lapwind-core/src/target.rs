//! Target temperatures (Gaming): fans run as fast as needed to keep each chip at or below its
//! target. Pure logic: fed averaged temperatures and the fans' actual speeds every tick, it says
//! how fast each fan should at least run. The service raises the firmware table to that speed.
//!
//! The firmware changes fan speed slowly (about 2-2.5% a second), so the controller never asks
//! for much more than the fan is already doing; otherwise it would keep asking while the fan
//! catches up, and overshoot.

use serde::{Deserialize, Serialize};

use crate::curve::MIN_PERCENT;

/// Targets allowed, leaving a margin below the forced full speed at 90 C.
pub const TARGETS_C: std::ops::RangeInclusive<u8> = 60..=85;
/// Speed added per second for each degree above the target.
const UP_PER_C_S: f32 = 0.6;
/// Never ask for more than this above the fan's actual speed.
const LEAD: f32 = 12.0;
/// Slow down only once this far below the target ...
const SLOW_BELOW_C: f32 = 3.0;
/// ... and by at most 5% every 10 s.
const DOWN_PER_S: f32 = 0.5;
/// "Not reachable" once at full speed and still this far above target ...
const UNREACHABLE_ABOVE_C: f32 = 1.0;
/// ... for this long: the chip takes a minute or two to come down once the fans are at full
/// speed (hardware test 5).
const UNREACHABLE_AFTER_S: f32 = 120.0;
/// The temperature trend is smoothed over about this long ...
const TREND_S: f32 = 15.0;
/// ... and counts as rising above this (about 5 C a minute) ...
const RISING_C_S: f32 = 0.08;
/// ... when the controller looks this far ahead: heading past the target within this time, it
/// speeds up before the target is reached (test 5: the GPU went from 55 to 68 C in 50 s when the
/// load came back, faster than the fans can follow) ...
const LOOK_AHEAD_S: f32 = 30.0;
/// ... counting at most this much of the predicted rise.
const LOOK_AHEAD_MAX_C: f32 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Targets {
    pub cpu_c: u8,
    pub gpu_c: u8,
    /// Both fans at the speed the hotter-running chip needs (default), or fan 1 for the CPU and
    /// fan 2 for the GPU.
    #[serde(default = "yes")]
    pub linked: bool,
}

fn yes() -> bool {
    true
}

impl Default for Targets {
    fn default() -> Targets {
        Targets { cpu_c: 80, gpu_c: 75, linked: true }
    }
}

impl Targets {
    pub fn check(&self) -> Result<(), String> {
        for (chip, t) in [("CPU", self.cpu_c), ("GPU", self.gpu_c)] {
            if !TARGETS_C.contains(&t) {
                return Err(format!(
                    "{chip} target must be {}-{} C, not {t} C",
                    TARGETS_C.start(),
                    TARGETS_C.end()
                ));
            }
        }
        Ok(())
    }
}

/// One chip's state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ChipState {
    pub target_c: u8,
    /// Averaged temperature last seen.
    pub temp_c: f32,
    /// Speed this chip asks for, percent.
    pub demand: f32,
    /// At full speed and still above target for two minutes.
    pub unreachable: bool,
    /// How fast the temperature is changing, C per second (smoothed).
    #[serde(default)]
    pub trend_c_s: f32,
}

#[derive(Debug, Clone)]
pub struct TargetController {
    targets: Targets,
    chips: [ChipState; 2],
    over_for: [f32; 2],
    /// The temperature at the last step, for the trend.
    last: [Option<f32>; 2],
    /// Fan 2 helping the CPU once fan 1 is at full speed (separate fans only).
    help: f32,
}

impl TargetController {
    /// Starts from the fans' current speeds, so taking over does not jolt them.
    pub fn new(targets: Targets, actual: [u8; 2]) -> TargetController {
        let start = |a: u8| f32::from(a.max(MIN_PERCENT));
        TargetController {
            targets,
            chips: [
                ChipState { target_c: targets.cpu_c, demand: start(actual[0]), ..Default::default() },
                ChipState { target_c: targets.gpu_c, demand: start(actual[1]), ..Default::default() },
            ],
            over_for: [0.0; 2],
            last: [None; 2],
            help: f32::from(MIN_PERCENT),
        }
    }

    pub fn targets(&self) -> Targets {
        self.targets
    }

    pub fn chips(&self) -> [ChipState; 2] {
        self.chips
    }

    /// One step. `temps` are averaged CPU and GPU temperatures, `actual` the fans' speeds now
    /// (percent), `dt` the seconds since the last step. Returns the speed each fan should at
    /// least run at.
    pub fn update(&mut self, temps: [f32; 2], actual: [u8; 2], dt: f32) -> [u8; 2] {
        let linked = self.targets.linked;
        // The fan whose speed limits how fast each chip's demand may rise.
        let actual_for = |chip: usize| -> f32 {
            if linked { f32::from(actual[0].max(actual[1])) } else { f32::from(actual[chip]) }
        };
        for chip in 0..2 {
            let c = &mut self.chips[chip];
            c.temp_c = temps[chip];
            if let Some(last) = self.last[chip] {
                let a = (dt / TREND_S).min(1.0);
                c.trend_c_s += a * ((temps[chip] - last) / dt - c.trend_c_s);
            }
            self.last[chip] = Some(temps[chip]);
            let rising = c.trend_c_s > RISING_C_S;
            let over = temps[chip] - f32::from(c.target_c);
            // Where the temperature is heading, if it is rising.
            let ahead = if rising { over + (c.trend_c_s * LOOK_AHEAD_S).min(LOOK_AHEAD_MAX_C) } else { over };
            if ahead > 0.0 {
                let ceiling = (actual_for(chip) + LEAD).max(c.demand);
                c.demand = (c.demand + UP_PER_C_S * ahead * dt).min(ceiling);
            } else if over <= -SLOW_BELOW_C && !rising {
                c.demand -= DOWN_PER_S * dt;
            }
            c.demand = c.demand.clamp(f32::from(MIN_PERCENT), 100.0);
            let saturated = c.demand >= 100.0 && over > UNREACHABLE_ABOVE_C;
            self.over_for[chip] = if saturated { self.over_for[chip] + dt } else { 0.0 };
            c.unreachable = self.over_for[chip] >= UNREACHABLE_AFTER_S;
        }

        // Separate fans: fan 2 also cools the CPU (test 3: about 2 C), so it joins in once fan 1
        // is at full speed and the CPU is still above its target.
        let cpu_over = temps[0] - f32::from(self.chips[0].target_c);
        if !linked && self.chips[0].demand >= 100.0 && cpu_over > 0.0 {
            self.help = (self.help + UP_PER_C_S * cpu_over * dt).min(f32::from(actual[1]) + LEAD).min(100.0);
        } else if cpu_over <= -SLOW_BELOW_C || self.chips[0].demand < 100.0 {
            self.help = (self.help - DOWN_PER_S * dt).max(f32::from(MIN_PERCENT));
        }

        let pct = |d: f32| d.ceil().clamp(f32::from(MIN_PERCENT), 100.0) as u8;
        let [cpu, gpu] = [self.chips[0].demand, self.chips[1].demand];
        if linked {
            let both = pct(cpu.max(gpu));
            [both, both]
        } else {
            [pct(cpu), pct(gpu.max(self.help))]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chip and its fan, from test 3's numbers: at about 60 W the GPU settles near 72 C with
    /// its fan at 40% and near 68 C at 100%; it takes about 30 s to move most of the way to a new
    /// temperature, and the fan changes speed by about 2% a second.
    struct Chip {
        temp: f32,
        heat: f32,
        fan: f32,
    }

    impl Chip {
        fn settles_at(&self) -> f32 {
            35.0 + self.heat / (4.55 + self.fan / 100.0)
        }
        fn step(&mut self, floor: u8, dt: f32) {
            let want = f32::from(floor);
            self.fan += (want - self.fan).clamp(-2.0 * dt, 2.0 * dt);
            self.temp += (self.settles_at() - self.temp) * dt / 30.0;
        }
    }

    /// Runs the GPU (fan 2, separate fans) for `secs`, with the averaging the service uses
    /// (5 readings). Returns (temperature, requested speed) for each second.
    fn run(
        ctl: &mut TargetController,
        chip: &mut Chip,
        secs: usize,
        heat: &dyn Fn(usize) -> f32,
    ) -> Vec<(f32, u8)> {
        let mut recent = vec![chip.temp; 5];
        let mut out = Vec::new();
        for s in 0..secs {
            chip.heat = heat(s);
            recent.remove(0);
            recent.push(chip.temp.round());
            let avg = recent.iter().sum::<f32>() / 5.0;
            let floors = ctl.update([60.0, avg], [40, chip.fan.round() as u8], 1.0);
            chip.step(floors[1], 1.0);
            out.push((chip.temp, floors[1]));
        }
        out
    }

    /// T-CORE-05: with the firmware's slow fan response, the controller must settle at the
    /// target instead of hunting, slow down gradually, and report a target it cannot reach.
    #[test]
    fn holds_a_target_with_a_slow_fan() {
        let targets = Targets { cpu_c: 80, gpu_c: 70, linked: false };
        let mut chip = Chip { temp: 60.0, heat: 183.2, fan: 40.0 };
        let mut ctl = TargetController::new(targets, [40, 40]);
        let v = run(&mut ctl, &mut chip, 900, &|_| 183.2);

        // Settled within 2 C above the target, and the requested speed steady.
        let late = &v[300..];
        let hottest = late.iter().map(|x| x.0).fold(0.0, f32::max);
        assert!(hottest <= 72.0, "chip reached {hottest:.1} C after settling");
        let (lo, hi) = late.iter().fold((100, 0), |(lo, hi), x| (lo.min(x.1), hi.max(x.1)));
        assert!(hi - lo <= 10, "requested speed hunted between {lo}% and {hi}%");
        assert!(!ctl.chips()[1].unreachable);

        // The load drops: speed falls, but no faster than 5% in 10 s.
        let before = v.last().unwrap().1;
        let v = run(&mut ctl, &mut chip, 300, &|_| 120.0);
        for w in v.windows(10) {
            assert!(w[0].1.saturating_sub(w[9].1) <= 5, "fell too fast: {w:?}");
        }
        assert!(v.last().unwrap().1 < before);

        // The load comes back (test 5 part B failed here): while the chip heats up, the speed
        // must not fall, and it must start rising before the chip reaches its target.
        let v = run(&mut ctl, &mut chip, 300, &|_| 183.2);
        let cross = v.iter().position(|x| x.0 >= 70.0).unwrap_or(v.len());
        let rise = v.windows(2).position(|w| w[1].1 > w[0].1).expect("speed never rose");
        for (i, w) in v.windows(2).enumerate().take(cross) {
            assert!(w[1].1 >= w[0].1, "speed fell at {i} s while the chip heated: {:?}", &v[..cross]);
        }
        assert!(rise < cross, "speed rose at {rise} s, chip reached the target at {cross} s");
        let peak = v.iter().map(|x| x.0).fold(0.0, f32::max);
        assert!(peak <= 71.0, "chip peaked at {peak:.1} C after the load came back");

        // A target the fans cannot reach: full speed, reported as not reachable.
        let mut ctl = TargetController::new(Targets { gpu_c: 60, ..targets }, [40, 40]);
        let mut chip = Chip { temp: 70.0, heat: 183.2, fan: 40.0 };
        let v = run(&mut ctl, &mut chip, 400, &|_| 183.2);
        assert_eq!(v.last().unwrap().1, 100);
        assert!(ctl.chips()[1].unreachable);
    }
}
