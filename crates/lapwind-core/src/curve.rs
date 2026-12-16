//! Fan curves, the firmware tables built from them, and loading those tables.
//!
//! The firmware works in steps: each of up to 16 zones has an upper temperature, a lower
//! temperature (where it drops back to the zone below) and a duty (0-200 = 0-100%). A curve here
//! is a list of points read the same way: from each point's temperature upward, at least that
//! speed. Below the first point, the first point's speed. Every table also gets a safety tail that
//! no curve can remove: at least 85% from 84 C, and 100% from 88 C.

use serde::{Deserialize, Serialize};

use crate::{
    Error, Result,
    ec::{Cleared, ControlBit, Ec, EcWrite, ReadReg, Set, TABLE_LEN, TableByte},
};

/// No fan below this while a custom curve is active.
pub const MIN_PERCENT: u8 = 30;
/// At least [`SAFETY_PERCENT`] from this temperature ...
pub const SAFETY_FROM_C: u8 = 84;
pub const SAFETY_PERCENT: u8 = 85;
/// ... and full speed from this one.
pub const FULL_FROM_C: u8 = 88;
/// The firmware drops back a zone only this far below the zone's lower edge.
pub const HYSTERESIS_C: u8 = 3;
pub const MAX_POINTS: usize = 8;
/// Points must lie in this range.
pub const POINT_TEMPS_C: std::ops::RangeInclusive<u8> = 20..=FULL_FROM_C;
const STEPS: usize = 16;
const UNREACHABLE_C: u8 = 115;

/// One point: from `temp_c` upward, at least `percent`. Stored as `[temp, percent]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point(pub u8, pub u8);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Curve(pub Vec<Point>);

impl Curve {
    /// The rules every curve must meet, whatever wrote it.
    pub fn check(&self) -> std::result::Result<(), String> {
        let p = &self.0;
        if p.is_empty() || p.len() > MAX_POINTS {
            return Err(format!("a curve needs 1 to {MAX_POINTS} points, not {}", p.len()));
        }
        for (i, &Point(t, pct)) in p.iter().enumerate() {
            if !POINT_TEMPS_C.contains(&t) {
                return Err(format!(
                    "point {t} C: temperatures must be {}-{} C",
                    POINT_TEMPS_C.start(),
                    POINT_TEMPS_C.end()
                ));
            }
            if !(MIN_PERCENT..=100).contains(&pct) {
                return Err(format!("point {t} C: speed must be {MIN_PERCENT}-100%, not {pct}%"));
            }
            if let Some(&Point(pt, ppct)) = i.checked_sub(1).map(|j| &p[j]) {
                if t <= pt {
                    return Err(format!("points must rise in temperature ({pt} C then {t} C)"));
                }
                if pct < ppct {
                    return Err(format!(
                        "speed must not fall as temperature rises ({ppct}% at {pt} C, then {pct}% at {t} C)"
                    ));
                }
            }
        }
        Ok(())
    }

    /// The speed this curve asks for at `t`, safety tail included.
    pub fn percent_at(&self, t: u8) -> u8 {
        let mut pct = self.0.first().map_or(100, |p| p.1);
        for &Point(pt, ppct) in &self.0 {
            if t >= pt {
                pct = ppct;
            }
        }
        if t >= FULL_FROM_C {
            100
        } else if t >= SAFETY_FROM_C {
            pct.max(SAFETY_PERCENT)
        } else {
            pct
        }
    }
}

fn duty(percent: u8) -> u8 {
    percent.min(100) * 2
}

/// One fan's table, as the firmware reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FanTable {
    up: [u8; STEPS],
    down: [u8; STEPS],
    duty: [u8; STEPS],
}

impl FanTable {
    /// From a checked curve, with every zone raised to at least `floor_percent`.
    pub fn new(curve: &Curve, floor_percent: u8) -> FanTable {
        debug_assert!(curve.check().is_ok());
        let floor = duty(floor_percent.max(MIN_PERCENT));
        let below: Vec<Point> = curve.0.iter().copied().filter(|p| p.0 < SAFETY_FROM_C).collect();
        let top = curve.0.iter().map(|p| p.1).max().unwrap_or(100);
        // (upper temperature, duty) for each zone in use.
        let mut zones: Vec<(u8, u8)> = Vec::new();
        for (k, p) in below.iter().enumerate() {
            let upper = below.get(k + 1).map_or(SAFETY_FROM_C, |n| n.0);
            zones.push((upper, duty(p.1)));
        }
        if zones.is_empty() {
            zones.push((SAFETY_FROM_C, duty(curve.0.first().map_or(100, |p| p.1))));
        }
        zones.push((FULL_FROM_C, duty(top.max(SAFETY_PERCENT))));
        zones.push((UNREACHABLE_C, duty(100)));

        let mut t = FanTable { up: [0; STEPS], down: [0; STEPS], duty: [duty(100); STEPS] };
        for (i, &(upper, d)) in zones.iter().enumerate() {
            t.up[i] = upper;
            t.down[i] = if i == 0 { 0 } else { zones[i - 1].0 - HYSTERESIS_C };
            t.duty[i] = d.max(floor);
        }
        for i in zones.len()..STEPS {
            t.up[i] = UNREACHABLE_C + i as u8;
            t.down[i] = UNREACHABLE_C - 1 + i as u8;
        }
        t
    }

    /// The zone the firmware uses at `t` while temperatures rise.
    fn zone(&self, t: u8) -> usize {
        self.up.iter().position(|&u| t < u).unwrap_or(STEPS - 1)
    }

    /// The duties the firmware may be running at `t`: the zone for a rising temperature, up to
    /// the zone it may still hold while falling (the hysteresis).
    pub fn duty_range(&self, t: u8) -> (u8, u8) {
        (self.duty[self.zone(t)], self.duty[self.zone(t.saturating_add(HYSTERESIS_C))])
    }

    /// The independent check made before any table is written: speeds never fall with
    /// temperature, never below the minimum, the safety tail present, zones in order.
    pub fn is_safe(&self) -> bool {
        let rising = self.up.windows(2).all(|w| w[0] < w[1]);
        let duties_rise = self.duty.windows(2).all(|w| w[0] <= w[1]);
        let min = self.duty.iter().all(|&d| d >= duty(MIN_PERCENT) && d <= 200);
        let hysteresis = (1..STEPS).all(|i| self.down[i] < self.up[i - 1] || self.up[i - 1] >= UNREACHABLE_C);
        let tail = self.duty[self.zone(SAFETY_FROM_C)] >= duty(SAFETY_PERCENT)
            && self.duty[self.zone(FULL_FROM_C)] == duty(100)
            && self.duty[self.zone(FULL_FROM_C - HYSTERESIS_C)] >= duty(SAFETY_PERCENT);
        rising && duties_rise && min && hysteresis && tail && self.down[0] == 0
    }

    fn bytes(&self) -> impl Iterator<Item = u8> + '_ {
        self.up.iter().chain(&self.down).chain(&self.duty).copied()
    }
    /// The lowest duty (percent) in the table: the speed the service has raised it to.
    pub fn floor_percent(&self) -> u8 {
        self.duty[0] / 2
    }
}

/// One step of a table change, costing one to three controller calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    /// Read the support flag; stop if custom curves are not supported.
    CheckSupport,
    /// Make sure a control bit is clear (read, then write if needed).
    Clear(ControlBit),
    /// Make sure a control bit is set.
    Set(ControlBit),
    /// Read a table byte and write it if it differs. Every byte is confirmed this way before
    /// custom curves go on.
    Byte(usize),
    /// Read back a byte Lapwind already knows; if it differs, write it and [`Op::Recheck`].
    Confirm(usize),
    /// Turn every table byte into an [`Op::Byte`]: the tables were not as Lapwind left them.
    Recheck,
    /// Write one duty in place, with curves on.
    Duty(usize),
}

impl Op {
    /// The most controller calls this step can take.
    fn max_calls(self) -> usize {
        match self {
            Op::CheckSupport => 1,
            Op::Recheck => 0,
            Op::Duty(_) => 2,
            _ => 3,
        }
    }
}

/// A change to the fan tables, carried out a few controller calls at a time so the service's
/// control loop (readings, safety rules, replies) keeps running: each controller call takes about
/// 150 ms on this laptop (hardware test 5), and a whole table about 130 calls.
///
/// A full load follows the tested order: curves off, separate tables and manual bit on, every
/// byte read and, if different, written and read back, and only then curves on. While it runs,
/// curves are off and the firmware's own table runs the fans. A change in place writes only
/// duties, with curves on, in an order that keeps both tables safe after every single write.
/// On any failure the firmware is put back in charge.
/// Table bytes as Lapwind last read or wrote them; `None` where unknown.
pub type Known = [Option<u8>; TABLE_LEN];

/// Known bytes a load reads back before trusting the rest; any difference means the full check.
const SPOT_CHECKS: usize = 4;

#[derive(Debug, Clone)]
pub struct TableJob {
    tables: [FanTable; 2],
    want: [u8; TABLE_LEN],
    known: Known,
    rechecked: bool,
    ops: std::collections::VecDeque<Op>,
    in_place: bool,
    changed: usize,
}

impl TableJob {
    /// A full load of both tables, with nothing known about what the controller holds. The fan
    /// mode must already be Normal or Turbo (not Boost).
    pub fn load(tables: &[FanTable; 2]) -> Result<TableJob> {
        TableJob::load_known(tables, &[None; TABLE_LEN])
    }

    /// A full load, skipping the bytes `known` says already hold the wanted value. A few of those
    /// are read back first; if any differs, every skipped byte is checked after all. A load after
    /// Lapwind has written the tables once then takes a few calls instead of about 100.
    pub fn load_known(tables: &[FanTable; 2], known: &Known) -> Result<TableJob> {
        if !tables.iter().all(FanTable::is_safe) {
            return Err(Error::Platform("refusing to load an unsafe fan table".into()));
        }
        let mut ops = vec![
            Op::CheckSupport,
            Op::Clear(ControlBit::Curves),
            Op::Set(ControlBit::Split),
            Op::Set(ControlBit::Manual),
        ];
        let want = TableJob::bytes(tables);
        let (skipped, unknown): (Vec<usize>, Vec<usize>) =
            (0..TABLE_LEN).partition(|&i| known[i] == Some(want[i]));
        let every = skipped.len().div_ceil(SPOT_CHECKS).max(1);
        ops.extend(skipped.iter().step_by(every).map(|&i| Op::Confirm(i)));
        ops.extend(unknown.into_iter().map(Op::Byte));
        ops.push(Op::Set(ControlBit::Curves));
        let mut job = TableJob::new(tables, ops, false);
        job.known = *known;
        Ok(job)
    }

    /// A change of duties only, to tables already loaded with curves on. Refused (before any
    /// controller call) if more than duties differ or no safe order exists.
    pub fn change_duties(loaded: &[FanTable; 2], new: &[FanTable; 2]) -> Result<TableJob> {
        let refuse = |why: &str| Err(Error::Platform(format!("cannot change the fan table in place: {why}")));
        if !new.iter().all(FanTable::is_safe) {
            return refuse("the new table is unsafe");
        }
        if loaded.iter().zip(new).any(|(a, b)| a.up != b.up || a.down != b.down) {
            return refuse("more than the speeds differ");
        }
        // Lower speeds from the coolest zone up, then raise them from the hottest zone down,
        // the two fans in turn: each table then never runs slower when hotter at any point in
        // between, and the hot zones, where the fans run, change first.
        let mut order = Vec::new();
        for i in 0..STEPS {
            order.extend((0..2).filter(|&f| new[f].duty[i] < loaded[f].duty[i]).map(|f| (f, i)));
        }
        for i in (0..STEPS).rev() {
            order.extend((0..2).filter(|&f| new[f].duty[i] > loaded[f].duty[i]).map(|f| (f, i)));
        }
        let mut now = *loaded;
        for &(f, i) in &order {
            now[f].duty[i] = new[f].duty[i];
            if !now[f].is_safe() {
                return refuse("an intermediate table would be unsafe");
            }
        }
        let ops = order.iter().map(|&(f, i)| Op::Duty(f * 3 * STEPS + 2 * STEPS + i)).collect();
        Ok(TableJob::new(new, ops, true))
    }

    fn bytes(tables: &[FanTable; 2]) -> [u8; TABLE_LEN] {
        let mut want = [0; TABLE_LEN];
        for (w, v) in want.iter_mut().zip(tables.iter().flat_map(FanTable::bytes)) {
            *w = v;
        }
        want
    }

    fn new(tables: &[FanTable; 2], ops: Vec<Op>, in_place: bool) -> TableJob {
        let want = TableJob::bytes(tables);
        TableJob {
            tables: *tables,
            want,
            known: [None; TABLE_LEN],
            rechecked: false,
            ops: ops.into(),
            in_place,
            changed: 0,
        }
    }

    /// A spot check found the tables changed since Lapwind last saw them, so every byte was checked.
    pub fn rechecked(&self) -> bool {
        self.rechecked
    }

    /// What the controller's tables hold as far as this job has seen; all unknown after an error.
    pub fn known(&self) -> &Known {
        &self.known
    }

    /// The tables once this job is done.
    pub fn tables(&self) -> &[FanTable; 2] {
        &self.tables
    }

    /// A change in place (curves stay on), not a full load (curves off until done).
    pub fn in_place(&self) -> bool {
        self.in_place
    }

    /// Table bytes changed so far.
    pub fn changed(&self) -> usize {
        self.changed
    }

    /// Carries on for at most `calls` controller calls (at least one step). `Ok(true)` once
    /// finished. On an error the firmware has been put back in charge, and the job is over.
    pub fn run(&mut self, ec: &Ec, calls: usize) -> Result<bool> {
        self.run_unless(ec, calls, &|| false)
    }

    /// As [`TableJob::run`], but also stops after a step once `stop` says so.
    pub fn run_unless(&mut self, ec: &Ec, calls: usize, stop: &dyn Fn() -> bool) -> Result<bool> {
        let mut spent = 0;
        while let Some(&op) = self.ops.front() {
            if spent > 0 && (spent + op.max_calls() > calls || stop()) {
                return Ok(false);
            }
            match self.step(ec, op) {
                Ok(n) => spent += n,
                Err(e) => {
                    self.ops.clear();
                    self.known = [None; TABLE_LEN];
                    let _ = crate::fan::firmware_automatic(ec);
                    return Err(e);
                }
            }
            self.ops.pop_front();
        }
        Ok(true)
    }

    /// Reads a table byte and writes it if it differs.
    fn byte(&mut self, ec: &Ec, i: usize) -> Result<usize> {
        let now = ec.read_table(i)?;
        self.known[i] = Some(now);
        if now == self.want[i] {
            return Ok(1);
        }
        ec.write(EcWrite::Table(TableByte::new(i, self.want[i])))?;
        self.known[i] = Some(self.want[i]);
        self.changed += 1;
        Ok(3)
    }

    fn step(&mut self, ec: &Ec, op: Op) -> Result<usize> {
        match op {
            Op::CheckSupport => {
                if ec.read(ReadReg::CurveSupport)? & 0x40 == 0 {
                    return Err(Error::Unsupported(
                        "custom fan curves (the controller's support flag is clear)",
                    ));
                }
                Ok(1)
            }
            Op::Clear(bit) => {
                let now = ec.read(bit.register())?;
                if !bit.is_set(now) {
                    return Ok(1);
                }
                ec.write(EcWrite::ClearControlBit(Cleared::new(bit, now)))?;
                Ok(3)
            }
            Op::Set(bit) => {
                let now = ec.read(bit.register())?;
                if bit.is_set(now) {
                    return Ok(1);
                }
                ec.write(EcWrite::SetControlBit(Set::new(bit, now)))?;
                Ok(3)
            }
            Op::Byte(i) => self.byte(ec, i),
            Op::Confirm(i) => {
                let calls = self.byte(ec, i)?;
                if calls > 1 && !self.ops.iter().any(|o| matches!(o, Op::Recheck)) {
                    // Something changed the tables since Lapwind last saw them: check every
                    // skipped byte before curves go on (the last op).
                    let last = self.ops.len() - 1;
                    self.ops.insert(last, Op::Recheck);
                }
                Ok(calls)
            }
            Op::Recheck => {
                self.rechecked = true;
                let last = self.ops.len() - 1;
                let pending: Vec<usize> = self
                    .ops
                    .iter()
                    .filter_map(|o| if let Op::Byte(i) = o { Some(*i) } else { None })
                    .collect();
                for i in (0..TABLE_LEN).filter(|i| !pending.contains(i)).rev() {
                    self.ops.insert(last, Op::Byte(i));
                }
                Ok(0)
            }
            Op::Duty(i) => {
                ec.write(EcWrite::Table(TableByte::new(i, self.want[i])))?;
                self.known[i] = Some(self.want[i]);
                self.changed += 1;
                Ok(2)
            }
        }
    }
}

/// Changes duties in place in one go; see [`TableJob::change_duties`]. Returns the bytes changed.
pub fn change_duties(ec: &Ec, loaded: &[FanTable; 2], new: &[FanTable; 2]) -> Result<usize> {
    let mut job = TableJob::change_duties(loaded, new)?;
    job.run(ec, usize::MAX)?;
    Ok(job.changed())
}

/// Loads both tables in one go; see [`TableJob::load`]. Returns the bytes changed.
pub fn load(ec: &Ec, tables: &[FanTable; 2]) -> Result<usize> {
    let mut job = TableJob::load(tables)?;
    job.run(ec, usize::MAX)?;
    Ok(job.changed())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ec::fake::FakeController;

    fn curve(p: &[(u8, u8)]) -> Curve {
        Curve(p.iter().map(|&(t, s)| Point(t, s)).collect())
    }

    /// T-CORE-02: an unsafe curve must never get through, whoever sent it.
    #[test]
    fn unsafe_curves_are_rejected() {
        let good = [
            curve(&[(50, 30)]),
            curve(&[(50, 30), (65, 40), (75, 60), (82, 80)]),
            curve(&[(40, 100)]),
            curve(&[(20, 30), (30, 30), (40, 35), (50, 40), (60, 50), (70, 60), (80, 80), (88, 100)]),
        ];
        for c in &good {
            assert_eq!(c.check(), Ok(()), "{c:?}");
        }
        let bad = [
            curve(&[]),
            curve(&[(50, 29)]),
            curve(&[(50, 0), (70, 100)]),
            curve(&[(50, 60), (70, 40)]),
            curve(&[(70, 40), (50, 60)]),
            curve(&[(60, 40), (60, 50)]),
            curve(&[(50, 101)]),
            curve(&[(10, 40)]),
            curve(&[(95, 100)]),
            curve(&[
                (20, 30),
                (30, 30),
                (40, 35),
                (50, 40),
                (60, 50),
                (70, 60),
                (80, 80),
                (84, 90),
                (88, 100),
            ]),
        ];
        for c in &bad {
            assert!(c.check().is_err(), "accepted {c:?}");
        }
    }

    /// T-CORE-13: a table built from any accepted curve must be safe: never below 30%, never
    /// slower when hotter, 85% from 84 C and full speed from 88 C, also after raising.
    #[test]
    fn tables_are_always_safe() {
        let c = curve(&[(50, 30), (65, 40), (75, 60)]);
        let t = FanTable::new(&c, 0);
        assert_eq!(&t.up[..5], [65, 75, 84, 88, 115]);
        assert_eq!(&t.down[..5], [0, 62, 72, 81, 85]);
        assert_eq!(&t.duty[..5], [60, 80, 120, 170, 200]);
        assert_eq!(t.duty_range(70), (80, 80));
        assert_eq!(t.duty_range(73), (80, 120));
        assert_eq!(t.duty_range(86), (170, 200));
        assert_eq!(t.duty_range(89), (200, 200));
        // Raised: the low end comes up, the hot end stays.
        let r = FanTable::new(&c, 55);
        assert_eq!(&r.duty[..5], [110, 110, 120, 170, 200]);

        // Every curve the checker accepts, built at every floor, passes the independent check.
        let mut n = 0;
        for a in (20..=88).step_by(4) {
            for b in (a + 1..=88).step_by(5) {
                for (pa, pb) in [(30, 30), (30, 100), (45, 60), (100, 100)] {
                    let c = curve(&[(a, pa), (b, pb)]);
                    if c.check().is_err() {
                        continue;
                    }
                    for floor in [0, 30, 64, 100] {
                        let t = FanTable::new(&c, floor);
                        assert!(t.is_safe(), "{c:?} floor {floor}: {t:?}");
                        for temp in 0..=120 {
                            let (lo, _) = t.duty_range(temp);
                            assert!(lo >= duty(c.percent_at(temp).max(floor.max(MIN_PERCENT))));
                        }
                        n += 1;
                    }
                }
            }
        }
        assert!(n > 500);
        // And the checker itself catches a broken table.
        let mut t = FanTable::new(&c, 0);
        t.duty[3] = 100;
        assert!(!t.is_safe());
    }

    /// T-CORE-04: custom curves must stay off if any table byte does not read back as written,
    /// and loading must touch only the table and the three control registers.
    #[test]
    fn curves_stay_off_when_a_byte_does_not_stick() {
        let tables = [FanTable::new(&curve(&[(50, 30), (70, 60)]), 0); 2];
        let f = FakeController::new(&[(0x78E, 0x68), (0x7C6, 0x00), (0x751, 0x10)]);
        let ec = f.ec().unwrap();
        // Two bytes (each table's first lower temperature, 0) already match.
        assert_eq!(load(&ec, &tables).unwrap(), 94);
        assert_eq!(f.get(0x7C6) & 0x04, 0x04);
        assert_eq!((f.get(0x7C5) & 0x80, f.get(0x741) & 0x01), (0x80, 0x01));
        assert!(
            f.writes()
                .iter()
                .all(|&(a, _)| (0xF00..0xF60).contains(&a) || [0x741, 0x7C5, 0x7C6].contains(&a))
        );
        // Loading the same tables again writes no table bytes.
        assert_eq!(load(&ec, &tables).unwrap(), 0);

        let f = FakeController::new(&[(0x78E, 0x68)]);
        f.stick(0xF25, 0x00);
        let ec = f.ec().unwrap();
        assert!(load(&ec, &tables).is_err());
        assert_eq!(f.get(0x7C6) & 0x04, 0, "curves switched on");
        assert_eq!((f.get(0x7C5), f.get(0x741)), (0, 0), "not handed back");

        // A change in place: every state in between is safe, and the bytes all land.
        let f = FakeController::new(&[(0x78E, 0x68)]);
        let ec = f.ec().unwrap();
        let c = curve(&[(50, 30), (60, 45), (70, 60), (80, 80)]);
        let low = [FanTable::new(&c, 0); 2];
        load(&ec, &low).unwrap();
        for (from, to) in [
            (low, [FanTable::new(&c, 70), FanTable::new(&c, 50)]),
            ([FanTable::new(&c, 70), FanTable::new(&c, 50)], [FanTable::new(&c, 35), FanTable::new(&c, 100)]),
        ] {
            let start = f.writes().len();
            assert!(change_duties(&ec, &from, &to).unwrap() > 0);
            let mut now = from;
            for &(a, v) in &f.writes()[start..] {
                let i = usize::from(a - 0xF00);
                let (fan, rest) = (i / 48, i % 48);
                assert!(rest >= 32, "wrote a temperature: {a:#X}");
                now[fan].duty[rest - 32] = v;
                assert!(now[fan].is_safe(), "unsafe in between: {:?}", now[fan]);
            }
            assert_eq!(now, to);
        }
        assert_eq!(f.get(0x7C6) & 0x04, 0x04);
        // A byte that does not stick in place: the firmware is put back in charge.
        f.stick(0xF20, 0x3C);
        let t = [FanTable::new(&c, 35), FanTable::new(&c, 100)];
        assert!(change_duties(&ec, &t, &[FanTable::new(&c, 60), FanTable::new(&c, 100)]).is_err());
        assert_eq!(f.get(0x7C6) & 0x04, 0, "curves left on after a failed change");

        // In steps of at most 8 calls: curves stay off until every byte is confirmed.
        let f = FakeController::new(&[(0x78E, 0x68), (0x7C6, 0x04)]);
        let ec = f.ec().unwrap();
        let mut job = TableJob::load(&tables).unwrap();
        let mut runs = 0;
        loop {
            let before = f.calls();
            let done = job.run(&ec, 8).unwrap();
            assert!(f.calls() - before <= 8, "{} calls in one step", f.calls() - before);
            runs += 1;
            if done {
                break;
            }
            assert_eq!(f.get(0x7C6) & 0x04, 0, "curves on before the load finished");
        }
        assert!(runs > 20);
        assert_eq!(f.get(0x7C6) & 0x04, 0x04);
        // A byte that will not stick, found part-way: handed back, and the job is over.
        let f = FakeController::new(&[(0x78E, 0x68)]);
        f.stick(0xF40, 0x07);
        let ec = f.ec().unwrap();
        let mut job = TableJob::load(&tables).unwrap();
        let mut result = Ok(false);
        while result == Ok(false) {
            result = job.run(&ec, 8).map_err(|_| ());
        }
        assert!(result.is_err());
        assert_eq!((f.get(0x7C6) & 0x04, f.get(0x7C5), f.get(0x741)), (0, 0, 0));
        assert_eq!(job.run(&ec, 8).ok(), Some(true), "a failed job did more");

        // No support flag: nothing written.
        let f = FakeController::new(&[(0x78E, 0x28)]);
        assert!(load(&f.ec().unwrap(), &tables).is_err());
        assert!(f.writes().is_empty());
    }
}
