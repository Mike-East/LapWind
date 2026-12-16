//! Custom fan control: loads the fan tables for the chosen mode's curve or target temperatures,
//! and raises a fan's table when it must follow more than its own chip (linked fans, a fan
//! following the other chip, target temperatures). The tables always keep the safety tail, so
//! the fans stay safe if the service stops; the safety rules in the controller still win.
//!
//! Each controller call takes about 150 ms (hardware test 5), so table changes run as jobs of a
//! few calls per step: the control loop, with its readings and safety rules, never waits long.

use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use lapwind_core::{
    control::{FanControl, FanRule, Source, target_base_curve},
    curve::{Curve, FanTable, HYSTERESIS_C, Known, MIN_PERCENT, Point, TableJob},
    ec::{ControlBit, Ec, TABLE_LEN},
    fan::{self, Mode},
    protocol::Reading,
    target::{ChipState, TargetController},
};

/// Curves and the target controller use temperatures averaged over this many readings.
const AVERAGE_OF: usize = 5;
const RETRY_AFTER: Duration = Duration::from_secs(60);
/// A table is rewritten only for a change of at least this (percent), or to reach 30% or 100%.
const MIN_CHANGE: u8 = 2;
/// Slowing down: at most this much per write ...
const DOWN_STEP: u8 = 2;
/// ... and one such write at most this often (seconds): 4% in 10 s, under the 5% rule. Steps of
/// 2% keep every 10-s stretch within it; the 3-4% steps of test 5 run 2 gave up to 10%.
const DOWN_EVERY_S: f32 = 5.0;
/// Controller calls a table job may make in one step: about 1.2 s.
pub const CALLS_PER_STEP: usize = 8;
/// Table bytes read per step while the firmware runs the fans: about 0.45 s, all known in 32 steps.
const LEARN_PER_STEP: usize = 3;
/// After loading, the fans get this long before checking that they follow their tables ...
const FOLLOW_AFTER: Duration = Duration::from_secs(40);
/// ... then a fan this far (percent) below its table for this many readings in a row is reported.
const FOLLOW_SLACK: u8 = 10;
const FOLLOW_READINGS: u32 = 45;
/// Check every this many steps that the custom tables are still switched on.
const CHECK_ON_EVERY: u32 = 10;

/// How a loaded table is changed: in place with custom curves left on (default; hardware test 5
/// showed the controller follows such changes), or by loading it again (curves off, write, on).
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum TableUpdate {
    InPlace,
    Reload,
}

struct Loaded {
    control: FanControl,
    mode: Mode,
    tables: [FanTable; 2],
    floors: [u8; 2],
    since: Instant,
    /// When these floors took effect (seconds on the step clock).
    written_s: f32,
}

/// A table job under way, and the setting it is for.
struct Pending {
    job: TableJob,
    control: FanControl,
    mode: Mode,
    floors: [u8; 2],
}

pub struct Fans {
    update: TableUpdate,
    loaded: Option<Loaded>,
    job: Option<Pending>,
    /// What the controller's tables hold, as far as Lapwind has read or written them. They stay
    /// there with curves off, so a later load (switching back to a mode) only spot-checks them.
    known: Box<Known>,
    /// Commands waiting for the control loop: a table job stops between calls for them.
    waiting: Option<Arc<AtomicUsize>>,
    recent: VecDeque<[u8; 2]>,
    target: Option<TargetController>,
    retry_at: Option<Instant>,
    last_step: Option<Instant>,
    steps: u32,
    /// Seconds of stepping, for the slow-down limit (one second a step in the unit tests).
    clock_s: f32,
    slow: [u32; 2],
    warned_slow: [bool; 2],
}

type Warn<'a> = &'a mut dyn FnMut(String);

impl Fans {
    pub fn new(update: TableUpdate) -> Fans {
        Fans {
            update,
            loaded: None,
            job: None,
            known: Box::new([None; TABLE_LEN]),
            waiting: None,
            recent: VecDeque::with_capacity(AVERAGE_OF),
            target: None,
            retry_at: None,
            last_step: None,
            steps: 0,
            clock_s: 0.0,
            slow: [0; 2],
            warned_slow: [false; 2],
        }
    }

    /// Lets table jobs stop early while commands wait (counted in `waiting`).
    pub fn interrupt_with(&mut self, waiting: Arc<AtomicUsize>) {
        self.waiting = Some(waiting);
    }

    fn command_waiting(&self) -> bool {
        self.waiting.as_ref().is_some_and(|w| w.load(Ordering::SeqCst) > 0)
    }

    /// Custom tables loaded and switched on.
    pub fn active(&self) -> bool {
        self.loaded.is_some()
    }

    /// A table job is under way.
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn floors(&self) -> Option<[u8; 2]> {
        self.loaded.as_ref().map(|l| l.floors)
    }

    pub fn targets(&self) -> Option<[ChipState; 2]> {
        self.target.as_ref().filter(|_| self.active() || self.busy()).map(TargetController::chips)
    }

    /// A new setting or mode: try at once, even after a refusal.
    pub fn retry_now(&mut self) {
        self.retry_at = None;
    }

    /// While the firmware runs the fans, reads a few table bytes not yet known, so the next switch
    /// to custom control only spot-checks them. Reading changes nothing.
    fn learn(&mut self, ec: &Ec) {
        let unknown: Vec<usize> =
            (0..TABLE_LEN).filter(|&i| self.known[i].is_none()).take(LEARN_PER_STEP).collect();
        for i in unknown {
            if self.command_waiting() {
                return;
            }
            match ec.read_table(i) {
                Ok(v) => self.known[i] = Some(v),
                Err(_) => return,
            }
        }
    }

    /// Stops the job under way, keeping what it learnt of the tables. True if there was one.
    fn drop_job(&mut self) -> bool {
        match self.job.take() {
            Some(p) => {
                *self.known = *p.job.known();
                true
            }
            None => false,
        }
    }

    /// Custom curves off: the firmware's own table runs the fans. Any job under way is dropped;
    /// the tables stay in the controller, unused.
    pub fn hand_back(&mut self, ec: &Ec, warn: Warn) {
        self.target = None;
        let had_job = self.drop_job();
        if self.loaded.take().is_some() || had_job {
            match fan::firmware_automatic(ec) {
                Ok(_) => log::info!("custom fan control off: firmware automatic"),
                Err(e) => warn(format!("could not switch custom curves off: {e}")),
            }
        }
    }

    fn average(&self) -> Option<[f32; 2]> {
        let n = self.recent.len() as f32;
        (n > 0.0).then(|| [0, 1].map(|c| self.recent.iter().map(|t| f32::from(t[c])).sum::<f32>() / n))
    }

    /// One step, about once a second. `want` is the setting to run, or `None` for the firmware
    /// (Turbo, automatic, a safety rule in force, or the fan mode not yet accepted). Makes at most
    /// [`CALLS_PER_STEP`] controller calls for tables, plus three every tenth step for a check.
    pub fn step(
        &mut self,
        ec: &Ec,
        want: Option<(&FanControl, Mode)>,
        reading: Option<&Reading>,
        warn: Warn,
    ) {
        let now = Instant::now();
        // Unit tests step a fixed second at a time, so time-based limits can be checked.
        let dt = if cfg!(test) {
            1.0
        } else {
            self.last_step.map_or(1.0, |t| (now - t).as_secs_f32()).clamp(0.1, 5.0)
        };
        self.clock_s += dt;
        self.last_step = Some(now);
        self.steps = self.steps.wrapping_add(1);
        if let Some(r) = reading {
            if self.recent.len() == AVERAGE_OF {
                self.recent.pop_front();
            }
            self.recent.push_back([r.cpu_c, r.gpu_c]);
        }

        let Some((control, mode)) = want.filter(|(c, _)| **c != FanControl::Auto) else {
            self.hand_back(ec, warn);
            self.learn(ec);
            return;
        };
        if self.retry_at.is_some_and(|t| now < t) {
            return;
        }
        let fits = |c: &FanControl, m: Mode| c == control && m == mode;
        // A full load for a setting no longer wanted is dropped: curves are off while it runs, so
        // the firmware is in charge until the next load. A change in place always finishes (it
        // is short, and every state on the way is safe).
        if self.job.as_ref().is_some_and(|p| !p.job.in_place() && !fits(&p.control, p.mode)) {
            self.drop_job();
        }
        let mut same = self.loaded.as_ref().is_some_and(|l| fits(&l.control, l.mode));
        if same && self.job.is_none() && self.steps.is_multiple_of(CHECK_ON_EVERY) && !self.still_on(ec, warn)
        {
            self.loaded = None;
            same = false;
        }
        match control {
            FanControl::Target(t) if self.target.as_ref().is_some_and(|c| c.targets() == *t) => {}
            _ => self.target = None,
        }
        if !same {
            self.slow = [0; 2];
            self.warned_slow = [false; 2];
        }
        let current = match &self.job {
            Some(p) if fits(&p.control, p.mode) => Some(p.floors),
            _ => self.loaded.as_ref().map(|l| l.floors).filter(|_| same),
        };
        let actual = reading.map_or([MIN_PERCENT; 2], |r| r.fan_percent);
        let avg = self.average();

        // Worked out every step, also while a job runs, so the target controller keeps its pace.
        let (bases, floors) = match control {
            FanControl::Auto => unreachable!("handled above"),
            FanControl::Curve(setup) => {
                let rules = setup.rules();
                let floors = [0, 1].map(|f| match avg {
                    Some(t) if rules[f].needs_service(f) => {
                        follow(&rules[f], t.map(|x| x.round() as u8), current.map(|c| c[f]))
                    }
                    _ => MIN_PERCENT,
                });
                ([0, 1].map(|f| base_curve(&rules[f], f)), floors)
            }
            FanControl::Target(t) => {
                let ctl = self.target.get_or_insert_with(|| TargetController::new(*t, actual));
                let floors = match avg {
                    Some(a) => ctl.update(a, actual, dt),
                    None => current.unwrap_or([MIN_PERCENT; 2]),
                };
                ([target_base_curve(), target_base_curve()], floors)
            }
        };

        if self.job.is_some() {
            self.run_job(ec, mode, warn);
            return;
        }
        // Slowing down goes in small, spaced steps; speeding up is never held back.
        let mut floors = floors;
        if let (true, Some(old), Some(l)) = (same, current, &self.loaded) {
            let may_lower = self.clock_s - l.written_s >= DOWN_EVERY_S;
            for (n, o) in floors.iter_mut().zip(old) {
                if *n < o {
                    *n = if may_lower { (*n).max(o.saturating_sub(DOWN_STEP)) } else { o };
                }
            }
        }
        if let (true, Some(old)) = (same, current) {
            let worth = |(n, o): (&u8, &u8)| {
                n.abs_diff(*o) >= MIN_CHANGE || (n != o && (*n == 100 || *n == MIN_PERCENT))
            };
            if !floors.iter().zip(&old).any(worth) {
                self.check_following(reading, warn);
                return;
            }
        }

        let tables = [0, 1].map(|f| FanTable::new(&bases[f], floors[f]));
        let in_place = match (&self.loaded, self.update) {
            (Some(l), TableUpdate::InPlace) => TableJob::change_duties(&l.tables, &tables).ok(),
            _ => None,
        };
        let job = match in_place {
            Some(j) => j,
            None => match TableJob::load_known(&tables, &self.known) {
                Ok(j) => {
                    // Curves go off for the load.
                    self.loaded = None;
                    j
                }
                Err(e) => {
                    self.retry_at = Some(now + RETRY_AFTER);
                    warn(format!("custom fan control in {} not applied: {e}", mode.name()));
                    return;
                }
            },
        };
        self.job = Some(Pending { job, control: control.clone(), mode, floors });
        self.run_job(ec, mode, warn);
    }

    /// Carries the job under way on by one share of controller calls.
    fn run_job(&mut self, ec: &Ec, mode: Mode, warn: Warn) {
        let waiting = self.waiting.clone();
        let stop = || waiting.as_ref().is_some_and(|w| w.load(Ordering::SeqCst) > 0);
        let Some(p) = &mut self.job else { return };
        match p.job.run_unless(ec, CALLS_PER_STEP, &stop) {
            Ok(false) => {}
            Ok(true) => {
                let Some(p) = self.job.take() else { return };
                *self.known = *p.job.known();
                if p.job.rechecked() {
                    log::warn!("the fan tables were not as Lapwind left them; every byte was checked");
                }
                let n = p.job.changed();
                let kept = self
                    .loaded
                    .as_ref()
                    .filter(|l| p.job.in_place() && l.control == p.control && l.mode == p.mode);
                if kept.is_some() {
                    log::info!("fan tables raised to {}% / {}% ({n} bytes)", p.floors[0], p.floors[1]);
                } else {
                    log::info!(
                        "custom fan control on in {}: {} ({n} bytes written{}, floors {}% / {}%)",
                        p.mode.name(),
                        describe(&p.control),
                        if p.job.in_place() { " in place" } else { "" },
                        p.floors[0],
                        p.floors[1]
                    );
                }
                let since = kept.map_or_else(Instant::now, |l| l.since);
                self.loaded = Some(Loaded {
                    control: p.control,
                    mode: p.mode,
                    tables: *p.job.tables(),
                    floors: p.floors,
                    since,
                    written_s: self.clock_s,
                });
            }
            Err(e) => {
                // The job has already left the firmware in charge.
                self.job = None;
                *self.known = [None; TABLE_LEN];
                self.loaded = None;
                self.target = None;
                self.retry_at = Some(Instant::now() + RETRY_AFTER);
                warn(format!(
                    "custom fan control in {} could not be applied ({e}); the firmware is in charge, trying again in a minute",
                    mode.name()
                ));
            }
        }
    }

    /// Whether custom curves are still switched on, as Lapwind left them.
    fn still_on(&mut self, ec: &Ec, warn: Warn) -> bool {
        let on = [ControlBit::Curves, ControlBit::Split, ControlBit::Manual]
            .iter()
            .all(|b| ec.read(b.register()).is_ok_and(|v| b.is_set(v)));
        if !on {
            warn("custom fan curves were switched off by other software; loading them again".into());
        }
        on
    }

    /// Reports a fan running well below what its table asks, once per load: the controller may
    /// not be following the table.
    fn check_following(&mut self, reading: Option<&Reading>, warn: Warn) {
        let (Some(l), Some(r)) = (&self.loaded, reading) else { return };
        if l.since.elapsed() < FOLLOW_AFTER {
            return;
        }
        for f in 0..2 {
            let chip_c = [r.cpu_c, r.gpu_c][f];
            let asked = l.tables[f].duty_range(chip_c).0 / 2;
            if r.fan_percent[f] + FOLLOW_SLACK < asked {
                self.slow[f] += 1;
            } else {
                self.slow[f] = 0;
            }
            if self.slow[f] == FOLLOW_READINGS && !self.warned_slow[f] {
                self.warned_slow[f] = true;
                warn(format!(
                    "fan {} runs at {}% but its table asks at least {asked}% at {chip_c} C; the controller may not be following the custom table",
                    f + 1,
                    r.fan_percent[f]
                ));
            }
        }
    }
}

/// The curve loaded into a fan's table. The firmware runs fan 1 from the CPU and fan 2 from the
/// GPU; a fan that follows only the other chip gets a flat table that the service raises.
fn base_curve(rule: &FanRule, fan: usize) -> Curve {
    match (rule.source, fan) {
        (Source::Gpu, 0) | (Source::Cpu, 1) => Curve(vec![Point(20, MIN_PERCENT)]),
        _ => rule.table_curve(fan).clone(),
    }
}

/// The speed a fan must at least run at under a curve, with the firmware's 3 C hysteresis:
/// up at once, down only once the curve would ask less even 3 C hotter.
fn follow(rule: &FanRule, t: [u8; 2], current: Option<u8>) -> u8 {
    let now = rule.wanted(t[0], t[1]);
    match current {
        Some(c) if now < c => {
            c.min(rule.wanted(t[0].saturating_add(HYSTERESIS_C), t[1].saturating_add(HYSTERESIS_C)))
        }
        _ => now,
    }
}

fn describe(c: &FanControl) -> String {
    match c {
        FanControl::Auto => "firmware automatic".into(),
        FanControl::Curve(s) => {
            format!("curve from {:?}{}", s.source, if s.linked { ", fans linked" } else { ", fans separate" })
                .to_lowercase()
        }
        FanControl::Target(t) => format!(
            "targets CPU {} C, GPU {} C, fans {}",
            t.cpu_c,
            t.gpu_c,
            if t.linked { "linked" } else { "separate" }
        ),
    }
}
