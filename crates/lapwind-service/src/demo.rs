//! A pretend laptop for `--demo`: the service runs on the core library's fake controller, so the
//! app can be tried without administrator rights and without touching any hardware. The
//! temperatures drift slowly, and the fans follow them roughly as the firmware would.

use std::time::Instant;

use lapwind_core::ec::{Ec, fake::FakeController};

const CPU_TEMP: u16 = 0x43E;
const GPU_TEMP: u16 = 0x44F;
const FAN_RPM: [u16; 2] = [0x464, 0x46C];
const FAN_DUTY: [u16; 2] = [0x75B, 0x75C];
const FAN_MODE: u16 = 0x751;
const BOOST: u8 = 0x40;
/// Fan curve support, as the real controller reports it.
const CURVE_SUPPORT: u16 = 0x78E;

pub struct Demo {
    fake: FakeController,
    started: Instant,
}

impl Demo {
    pub fn start() -> Result<(Demo, Ec), String> {
        let fake = FakeController::new(&[(CURVE_SUPPORT, 0x68)]);
        // As slow as the real controller, so the app is tried at real speed.
        fake.call_time(std::time::Duration::from_millis(150));
        let ec = fake.ec().map_err(|e| e.to_string())?;
        let demo = Demo { fake, started: Instant::now() };
        demo.tick();
        Ok((demo, ec))
    }

    /// Moves the pretend readings on; called before each control step.
    pub fn tick(&self) {
        let t = self.started.elapsed().as_secs_f32();
        let cpu = 64.0 + 9.0 * (t / 45.0).sin() + 2.0 * (t / 7.0).sin();
        let gpu = 60.0 + 11.0 * (t / 80.0 + 1.0).sin();
        self.fake.set(CPU_TEMP, cpu.round() as u8);
        self.fake.set(GPU_TEMP, gpu.round() as u8);
        let hotter = cpu.max(gpu);
        let duty = if self.fake.get(FAN_MODE) == BOOST {
            200.0
        } else {
            (2.0 * (30.0 + (hotter - 50.0) * 2.2)).clamp(60.0, 200.0)
        };
        for fan in 0..2 {
            let d = duty - fan as f32 * 4.0;
            self.fake.set(FAN_DUTY[fan], d as u8);
            let [hi, lo] = ((d / 2.0 * 52.0) as u16).to_be_bytes();
            self.fake.set(FAN_RPM[fan], hi);
            self.fake.set(FAN_RPM[fan] + 1, lo);
        }
    }
}
