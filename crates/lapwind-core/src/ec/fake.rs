//! A pretend controller for tests: registers held in memory, every write recorded.
//!
//! Available to other crates with the `fake` feature. It goes through [`Ec`] like the real
//! controller, so the same checks apply.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use super::{Ec, PROJECT_GK7NXXR, RawPort, ReadReg};
use crate::Result;

#[derive(Default)]
struct State {
    regs: HashMap<u16, u8>,
    writes: Vec<(u16, u8)>,
    ignore_writes: bool,
    stuck: HashMap<u16, u8>,
    calls: usize,
    call_time: Duration,
}

/// Cloning gives another handle to the same pretend controller.
#[derive(Clone, Default)]
pub struct FakeController(Arc<Mutex<State>>);

impl FakeController {
    /// A GK7NXXR with these registers set. Every other register reads 0.
    pub fn new(regs: &[(u16, u8)]) -> FakeController {
        let f = FakeController::default();
        f.set(ReadReg::ProjectId as u16, PROJECT_GK7NXXR);
        for &(addr, value) in regs {
            f.set(addr, value);
        }
        f
    }

    /// Connects as [`Ec::open`] would, including the model check.
    pub fn ec(&self) -> Result<Ec> {
        Ec::with_port(Box::new(self.clone()))
    }

    /// Changes a register as the hardware might, for example a temperature.
    pub fn set(&self, addr: u16, value: u8) {
        self.state().regs.insert(addr, value);
    }

    pub fn get(&self, addr: u16) -> u8 {
        *self.state().regs.get(&addr).unwrap_or(&0)
    }

    /// Every write so far, in order.
    pub fn writes(&self) -> Vec<(u16, u8)> {
        self.state().writes.clone()
    }

    /// When on, writes are recorded but have no effect, like a controller that refuses them.
    pub fn ignore_writes(&self, ignore: bool) {
        self.state().ignore_writes = ignore;
    }

    /// This register always reads `value` and ignores writes, like a byte that will not stick.
    pub fn stick(&self, addr: u16, value: u8) {
        self.state().stuck.insert(addr, value);
    }

    /// Makes every call take this long, as on the real controller (about 0.15 s), for trying
    /// how the service feels. The pause is taken outside the lock.
    pub fn call_time(&self, t: Duration) {
        self.state().call_time = t;
    }

    /// Controller calls (reads and writes) so far.
    pub fn calls(&self) -> usize {
        self.state().calls
    }

    fn pause(&self) {
        let t = self.state().call_time;
        if !t.is_zero() {
            std::thread::sleep(t);
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // A test that panicked while holding the lock has already failed.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl RawPort for FakeController {
    fn read(&self, addr: u16) -> Result<u8> {
        self.pause();
        let mut s = self.state();
        s.calls += 1;
        Ok(*s.stuck.get(&addr).or_else(|| s.regs.get(&addr)).unwrap_or(&0))
    }

    fn write(&self, addr: u16, value: u8) -> Result<()> {
        self.pause();
        let mut s = self.state();
        s.calls += 1;
        s.writes.push((addr, value));
        if !s.ignore_writes && !s.stuck.contains_key(&addr) {
            s.regs.insert(addr, value);
        }
        Ok(())
    }
}
