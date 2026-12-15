//! The control loop's state: owns the controller connection, applies the mode, runs the safety
//! rules, keeps the history, and answers client requests. Runs on one thread.

use std::{
    collections::VecDeque,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use lapwind_core::{
    ec::{Ec, FanMode},
    fan::{self, Mode},
    keyboard::{Brightness, Keyboard, Speed},
    lightbar,
    monitor::Snapshot,
    protocol::{Reading, Reply, Request, Status, Warning},
    safety::{Reason, SafetyRules, Verdict},
    settings::{KeyboardLight, LightbarLight, Lighting, Settings},
};

use crate::logger::now;

/// One sample every 2 s for an hour.
const HISTORY_LEN: usize = 1800;
const WARNINGS_KEPT: usize = 20;
const RETRY_AFTER_REFUSAL: Duration = Duration::from_secs(60);

pub struct Controller {
    ec: Ec,
    settings: Settings,
    settings_path: PathBuf,
    /// The file on disk was rejected; it is kept aside before the first save.
    settings_rejected: bool,
    rules: SafetyRules,
    /// The fan mode last written and confirmed.
    applied: Option<FanMode>,
    /// Another program set a fan mode Lapwind does not know: leave it until the user chooses.
    hold_off: bool,
    refused_until: Option<Instant>,
    read_failures: u32,
    last: Option<Reading>,
    history: VecDeque<Reading>,
    warnings: VecDeque<Warning>,
    started: Instant,
    ticks: u64,
}

impl Controller {
    /// Hands control to the firmware, then applies the saved mode and its lighting.
    pub fn start(ec: Ec, settings_path: PathBuf) -> Controller {
        let mut c = Controller {
            ec,
            settings: Settings::default(),
            settings_path,
            settings_rejected: false,
            rules: SafetyRules::default(),
            applied: None,
            hold_off: false,
            refused_until: None,
            read_failures: 0,
            last: None,
            history: VecDeque::with_capacity(HISTORY_LEN),
            warnings: VecDeque::new(),
            started: Instant::now(),
            ticks: 0,
        };
        match fan::firmware_automatic(&c.ec) {
            Ok(0) => log::info!("fans in firmware automatic (custom curves were already off)"),
            Ok(n) => log::info!("fans in firmware automatic ({n} control bits cleared)"),
            Err(e) => c.warn(format!("could not switch custom curves off: {e}")),
        }
        c.load_settings();
        log::info!("mode {}", c.settings.mode.name());
        c.apply_fan_mode();
        c.apply_lighting(c.settings.mode);
        c
    }

    fn load_settings(&mut self) {
        match std::fs::read(&self.settings_path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                log::info!("no settings file yet; using the defaults");
            }
            Err(e) => self.reject_settings(format!("could not be read: {e}")),
            Ok(bytes) => match String::from_utf8(bytes)
                .map_err(|_| "is not text".to_string())
                .and_then(|t| Settings::parse(&t))
            {
                Ok(s) => {
                    log::info!("settings loaded from {}", self.settings_path.display());
                    self.settings = s;
                }
                Err(e) => self.reject_settings(e),
            },
        }
    }

    fn reject_settings(&mut self, why: String) {
        self.settings_rejected = true;
        self.warn(format!(
            "settings file {} ignored ({why}); using the defaults: Quiet, firmware automatic, lighting unchanged",
            self.settings_path.display()
        ));
    }

    fn save_settings(&mut self) {
        let path = &self.settings_path;
        let result = (|| -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            if self.settings_rejected && path.exists() {
                std::fs::rename(path, path.with_extension("toml.rejected"))?;
            }
            let tmp = path.with_extension("toml.new");
            std::fs::write(&tmp, self.settings.to_text())?;
            std::fs::rename(&tmp, path)
        })();
        match result {
            Ok(()) => self.settings_rejected = false,
            Err(e) => self.warn(format!("could not save the settings: {e}")),
        }
    }

    fn warn(&mut self, text: String) {
        log::warn!("{text}");
        if self.warnings.len() == WARNINGS_KEPT {
            self.warnings.pop_front();
        }
        self.warnings.push_back(Warning { time: now(), text });
    }

    fn wanted(&self) -> FanMode {
        match self.rules.verdict() {
            Verdict::FullSpeed(_) => FanMode::Boost,
            Verdict::Normal | Verdict::FirmwareOnly(_) => self.settings.mode.fan_mode(),
        }
    }

    /// Writes the fan mode if it differs from the one last confirmed. A refused write is tried
    /// three times, then the firmware is left in charge and the write retried a minute later.
    fn apply_fan_mode(&mut self) {
        let want = self.wanted();
        let forced = matches!(self.rules.verdict(), Verdict::FullSpeed(_));
        if self.applied == Some(want) || (self.hold_off && !forced) {
            return;
        }
        if self.refused_until.is_some_and(|t| Instant::now() < t) {
            return;
        }
        let mut last_error = None;
        for attempt in 0..3 {
            if attempt > 0 {
                thread::sleep(Duration::from_millis(200));
            }
            match fan::set_mode(&self.ec, want) {
                Ok(()) => {
                    self.applied = Some(want);
                    self.refused_until = None;
                    log::info!("controller fan mode set to 0x{:02X}", want as u8);
                    return;
                }
                Err(e) => last_error = Some(e),
            }
        }
        self.applied = None;
        self.refused_until = Some(Instant::now() + RETRY_AFTER_REFUSAL);
        let _ = fan::firmware_automatic(&self.ec);
        self.warn(format!(
            "the controller refused fan mode 0x{:02X} three times ({}); the firmware is left in charge, trying again in a minute",
            want as u8,
            last_error.map(|e| e.to_string()).unwrap_or_default()
        ));
    }

    fn apply_lighting(&mut self, mode: Mode) {
        let Some(l) = self.settings.lighting.get(mode).cloned() else { return };
        if let Err(e) = self.light(&l) {
            self.warn(format!("lighting for {} not applied: {e}", mode.name()));
        }
    }

    fn light(&self, l: &Lighting) -> lapwind_core::Result<()> {
        if let Some(k) = l.keyboard {
            let kb = Keyboard::open()?;
            match k {
                KeyboardLight::Off => kb.off()?,
                KeyboardLight::Colour { colour, brightness } => {
                    kb.solid(colour, Brightness::new(brightness)?)?
                }
                KeyboardLight::Effect { effect, brightness, speed, colour, direction } => {
                    kb.effect(effect, Speed::new(speed)?, Brightness::new(brightness)?, colour, direction)?
                }
            }
        }
        match l.lightbar {
            Some(LightbarLight::Off) => lightbar::off(&self.ec)?,
            Some(LightbarLight::Colour { colour }) => lightbar::solid(&self.ec, colour)?,
            Some(LightbarLight::Rainbow) => lightbar::rainbow(&self.ec)?,
            None => {}
        }
        Ok(())
    }

    /// One pass of the control loop, about once a second.
    pub fn tick(&mut self) {
        self.ticks += 1;
        let reading = match Snapshot::read(&self.ec) {
            Ok(s) => {
                self.read_failures = 0;
                Some(Reading {
                    time: now(),
                    cpu_c: s.cpu_c,
                    gpu_c: s.gpu_c,
                    fan_rpm: [s.fans[0].rpm, s.fans[1].rpm],
                    fan_percent: [s.fans[0].duty_percent, s.fans[1].duty_percent],
                    fan_mode_raw: s.mode_raw,
                })
            }
            Err(e) => {
                self.read_failures += 1;
                if self.read_failures == 1 {
                    log::warn!("could not read the sensors: {e}");
                }
                None
            }
        };

        let before = self.rules.verdict();
        let verdict = self.rules.update(reading.map(|r| (r.cpu_c, r.gpu_c)));
        if verdict != before {
            self.report(before, verdict, reading);
        }

        if let (Some(r), Some(applied)) = (reading, self.applied)
            && r.fan_mode_raw != applied as u8
        {
            self.changed_elsewhere(r.fan_mode_raw);
        }
        self.apply_fan_mode();

        if let Some(r) = reading {
            self.last = Some(r);
            if self.ticks.is_multiple_of(2) {
                if self.history.len() == HISTORY_LEN {
                    self.history.pop_front();
                }
                self.history.push_back(r);
            }
        }
    }

    fn report(&mut self, before: Verdict, now: Verdict, r: Option<Reading>) {
        let temps = r.map(|r| format!("CPU {} C, GPU {} C", r.cpu_c, r.gpu_c)).unwrap_or_default();
        let mode = self.settings.mode.name();
        match now {
            Verdict::FullSpeed(Reason::Overheat) => self.warn(format!("{temps}: both fans to full speed")),
            Verdict::FullSpeed(Reason::BadReadings) => {
                self.warn("temperatures cannot be read: both fans to full speed".into())
            }
            Verdict::FirmwareOnly(_) => self.warn(format!(
                "temperatures unreadable for a minute: the firmware is left in charge ({mode})"
            )),
            Verdict::Normal => match before {
                Verdict::FullSpeed(Reason::Overheat) => log::info!("{temps}: cooled down, back to {mode}"),
                _ => log::info!("temperatures readable again ({temps}), back to {mode}"),
            },
        }
    }

    /// Another program changed the fan mode. Lapwind follows a known mode rather than fight
    /// over it; the safety rules still win.
    fn changed_elsewhere(&mut self, raw: u8) {
        if matches!(self.rules.verdict(), Verdict::FullSpeed(_)) {
            self.warn(format!("fan mode changed to 0x{raw:02X} by other software during full speed; setting full speed again"));
            self.applied = None;
            return;
        }
        match FanMode::from_raw(raw) {
            Some(m) => {
                let mode = Mode::from_fan_mode(m);
                self.warn(format!("fan mode changed to {} by other software; following it", mode.name()));
                self.applied = Some(m);
                self.settings.mode = mode;
                self.save_settings();
                self.apply_lighting(mode);
            }
            None => {
                self.warn(format!(
                    "fan mode register set to 0x{raw:02X} by other software; Lapwind leaves it until you choose a mode"
                ));
                self.applied = None;
                self.hold_off = true;
            }
        }
    }

    pub fn handle(&mut self, request: Request) -> Reply {
        match request {
            Request::Status => Reply::Status(Box::new(Status {
                version: env!("CARGO_PKG_VERSION").into(),
                mode: self.settings.mode,
                safety: self.rules.verdict(),
                reading: self.last,
                warnings: self.warnings.iter().cloned().collect(),
                uptime_s: self.started.elapsed().as_secs(),
            })),
            Request::SetMode { mode } => {
                self.choose(mode);
                Reply::Done { message: self.mode_message() }
            }
            Request::Reset => {
                if let Err(e) = fan::firmware_automatic(&self.ec) {
                    return Reply::Error { message: format!("could not switch custom curves off: {e}") };
                }
                self.choose(Mode::Quiet);
                Reply::Done { message: format!("firmware automatic. {}", self.mode_message()) }
            }
            Request::SetLighting { mode, lighting } => {
                if let Some(Err(e)) = lighting.as_ref().map(Lighting::check) {
                    return Reply::Error { message: e };
                }
                self.settings.lighting.set(mode, lighting);
                self.save_settings();
                if mode == self.settings.mode {
                    self.apply_lighting(mode);
                }
                Reply::Done { message: format!("lighting for {} saved", mode.name()) }
            }
            Request::History { since } => Reply::History {
                samples: self.history.iter().filter(|r| since.is_none_or(|s| r.time > s)).copied().collect(),
            },
        }
    }

    fn choose(&mut self, mode: Mode) {
        log::info!("mode {} chosen", mode.name());
        self.settings.mode = mode;
        self.hold_off = false;
        self.refused_until = None;
        self.save_settings();
        self.apply_fan_mode();
        self.apply_lighting(mode);
    }

    fn mode_message(&self) -> String {
        let mode = self.settings.mode.name();
        match self.rules.verdict() {
            Verdict::FullSpeed(_) => {
                format!("mode {mode}; fans stay at full speed until the safety rule ends")
            }
            _ if self.applied == Some(self.settings.mode.fan_mode()) => format!("mode {mode}"),
            _ => format!("mode {mode} chosen, but the controller has not accepted it yet (see status)"),
        }
    }
}

impl Drop for Controller {
    /// Leaves the fans to the firmware in Quiet, also after a panic.
    fn drop(&mut self) {
        let curves = fan::firmware_automatic(&self.ec);
        let mode = fan::set_mode(&self.ec, FanMode::Normal);
        match (curves, mode) {
            (Ok(_), Ok(())) => log::info!("handed back: firmware automatic, controller normal mode"),
            (c, m) => log::error!(
                "hand-back incomplete (curves: {:?}, mode: {:?}); run `lapwind-cli reset`",
                c.err().map(|e| e.to_string()),
                m.err().map(|e| e.to_string())
            ),
        }
    }
}
