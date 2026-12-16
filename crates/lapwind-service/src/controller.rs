//! The control loop's state: owns the controller connection, applies the mode, runs the safety
//! rules, keeps the history, and answers client requests. Runs on one thread.

use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

use lapwind_core::{
    control::FanControl,
    ec::{ControlBit, Ec, FanMode, ReadReg},
    fan::{self, Mode},
    keyboard::{Brightness, Keyboard, Speed},
    lightbar,
    monitor::Snapshot,
    protocol::{FanStatus, Reading, Reply, Request, Status, TRIAL_S, Warning},
    safety::{Reason, SafetyRules, Verdict},
    settings::{KeyboardLight, LightbarLight, Lighting, Settings},
};

use crate::{
    fans::{Fans, TableUpdate},
    logger::now,
};

/// One sample every 2 s for an hour.
const HISTORY_LEN: usize = 1800;
const WARNINGS_KEPT: usize = 20;
const RETRY_AFTER_REFUSAL: Duration = Duration::from_secs(60);

/// A fan setting on trial, and the one it replaced.
struct Trial {
    until: Instant,
    mode: Mode,
    previous: FanControl,
}

/// What clients read (status, settings, history), published by the loop after every round and
/// command, so the pipe answers these at once instead of waiting for the loop.
#[derive(Default)]
pub struct Board {
    pub status: Option<Status>,
    pub settings: Option<Settings>,
    pub history: VecDeque<Reading>,
}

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
    /// Left by a command for [`Controller::finish`].
    fans_due: bool,
    lighting_due: bool,
    /// A lighting shown while it is edited, not saved.
    preview: Option<Lighting>,
    refused_until: Option<Instant>,
    read_failures: u32,
    last: Option<Reading>,
    /// False in demo mode: keyboard lighting is skipped, so no real device is touched.
    keyboard: bool,
    history: VecDeque<Reading>,
    warnings: VecDeque<Warning>,
    started: Instant,
    ticks: u64,
    fans: Fans,
    trial: Option<Trial>,
}

impl Controller {
    /// Hands control to the firmware, then applies the saved mode and its lighting.
    pub fn start(ec: Ec, settings_path: PathBuf, update: TableUpdate, keyboard: bool) -> Controller {
        let mut c = Controller {
            ec,
            settings: Settings::default(),
            settings_path,
            settings_rejected: false,
            rules: SafetyRules::default(),
            applied: None,
            hold_off: false,
            fans_due: false,
            lighting_due: false,
            preview: None,
            refused_until: None,
            read_failures: 0,
            last: None,
            keyboard,
            history: VecDeque::with_capacity(HISTORY_LEN),
            warnings: VecDeque::new(),
            started: Instant::now(),
            ticks: 0,
            fans: Fans::new(update),
            trial: None,
        };
        match fan::firmware_automatic(&c.ec) {
            Ok(0) => log::info!("fans in firmware automatic (custom curves were already off)"),
            Ok(n) => log::info!("fans in firmware automatic ({n} control bits cleared)"),
            Err(e) => c.warn(format!("could not switch custom curves off: {e}")),
        }
        c.load_settings();
        log::info!("mode {}", c.settings.mode.name());
        c.apply_fan_mode();
        c.step_fans(None);
        c.apply_lighting();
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

    /// Saves the settings. A fan setting on trial is not saved until kept.
    fn save_settings(&mut self) {
        let mut saved = self.settings.clone();
        if let Some(t) = &self.trial {
            saved.fans.set(t.mode, t.previous.clone());
        }
        let path = &self.settings_path;
        let result = (|| -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            if self.settings_rejected && path.exists() {
                std::fs::rename(path, path.with_extension("toml.rejected"))?;
            }
            let tmp = path.with_extension("toml.new");
            std::fs::write(&tmp, saved.to_text())?;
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

    /// Shows the lighting being previewed, or else the lighting in use in the current mode. With
    /// no lighting set yet, the lights are left as they are.
    fn apply_lighting(&mut self) {
        let mode = self.settings.mode;
        let Some(l) = self.preview.clone().or_else(|| self.settings.lighting.in_use(mode).cloned()) else {
            return;
        };
        if let Err(e) = self.light(&l) {
            let what = if self.preview.is_some() {
                "lighting preview".into()
            } else {
                format!("lighting for {}", mode.name())
            };
            self.warn(format!("{what} not applied: {e}"));
        }
    }

    fn light(&self, l: &Lighting) -> lapwind_core::Result<()> {
        if self.keyboard {
            let kb = Keyboard::open()?;
            match l.keyboard {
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
            LightbarLight::Off => lightbar::off(&self.ec)?,
            LightbarLight::Colour { colour } => lightbar::solid(&self.ec, colour)?,
            LightbarLight::Rainbow => lightbar::rainbow(&self.ec)?,
        }
        Ok(())
    }

    /// One pass of the control loop, about once a second.
    #[cfg(test)]
    pub fn tick(&mut self) {
        self.tick_unless(&|| false);
    }

    /// One pass of the control loop, unless `stop` says a command is waiting before the sensor
    /// round is complete: then nothing is decided and false is returned, so the command can be
    /// handled and the round run again.
    pub fn tick_unless(&mut self, stop: &dyn Fn() -> bool) -> bool {
        self.finish();
        let reading = match Snapshot::read_unless(&self.ec, stop) {
            Ok(None) => return false,
            Ok(Some(s)) => {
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
        self.ticks += 1;

        if let Some(r) = reading {
            self.rules.fans([0, 1].map(|f| (r.fan_rpm[f], r.fan_percent[f])));
        }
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
        // The trial runs from when the fans are on the new setting.
        if self.fans.busy()
            && let Some(t) = &mut self.trial
        {
            t.until = Instant::now() + Duration::from_secs(TRIAL_S);
        }
        if self.trial.as_ref().is_some_and(|t| Instant::now() >= t.until) {
            self.end_trial("the 30-second trial ended");
        }
        if self.rules.verdict() != Verdict::Normal {
            // Before full speed: custom tables could hold the fans back.
            self.fans_off();
        }
        self.apply_fan_mode();
        self.step_fans(reading.as_ref());

        if let Some(r) = reading {
            self.last = Some(r);
            if self.ticks.is_multiple_of(2) {
                if self.history.len() == HISTORY_LEN {
                    self.history.pop_front();
                }
                self.history.push_back(r);
            }
        }
        true
    }

    /// Runs the chosen mode's fan setting, or leaves the fans to the firmware while a safety
    /// rule is in force, the fan mode is not accepted, or another program's mode is left alone.
    fn step_fans(&mut self, reading: Option<&Reading>) {
        let mode = self.settings.mode;
        let run = self.rules.verdict() == Verdict::Normal
            && !self.hold_off
            && self.applied == Some(mode.fan_mode());
        let want = self.settings.fans.get(mode).filter(|_| run).map(|c| (c, mode));
        let mut warnings = Vec::new();
        self.fans.step(&self.ec, want, reading, &mut |w| warnings.push(w));
        for w in warnings {
            self.warn(w);
        }
    }

    fn fans_off(&mut self) {
        let mut warnings = Vec::new();
        self.fans.hand_back(&self.ec, &mut |w| warnings.push(w));
        for w in warnings {
            self.warn(w);
        }
    }

    /// Undoes a fan setting on trial. The saved file never held it.
    fn end_trial(&mut self, why: &str) {
        if let Some(t) = self.trial.take() {
            log::info!("{why}: fan setting for {} undone", t.mode.name());
            self.settings.fans.set(t.mode, t.previous);
            self.fans.retry_now();
        }
    }

    fn report(&mut self, before: Verdict, now: Verdict, r: Option<Reading>) {
        let temps = r.map(|r| format!("CPU {} C, GPU {} C", r.cpu_c, r.gpu_c)).unwrap_or_default();
        let mode = self.settings.mode.name();
        match now {
            Verdict::FullSpeed(Reason::Overheat) => self.warn(format!("{temps}: both fans to full speed")),
            Verdict::FullSpeed(Reason::FanStalled) => {
                let fans = r
                    .map(|r| {
                        format!(
                            " (fans {} / {} rpm, asked {}% / {}%)",
                            r.fan_rpm[0], r.fan_rpm[1], r.fan_percent[0], r.fan_percent[1]
                        )
                    })
                    .unwrap_or_default();
                self.warn(format!("a fan is far slower than asked{fans}: both fans to full speed"))
            }
            Verdict::FullSpeed(Reason::BadReadings) => {
                self.warn("temperatures cannot be read: both fans to full speed".into())
            }
            Verdict::FirmwareOnly(_) => self.warn(format!(
                "temperatures unreadable for a minute: the firmware is left in charge ({mode})"
            )),
            Verdict::Normal => match before {
                Verdict::FullSpeed(Reason::Overheat) => log::info!("{temps}: cooled down, back to {mode}"),
                Verdict::FullSpeed(Reason::FanStalled) => {
                    log::info!("both fans turning again, back to {mode}")
                }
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
        // From Turbo (0x50) the mode button only clears the turbo bit, leaving boost (0x40): seen in
        // hardware test T-HW-08. That is the button's step out of Turbo, to Gaming; followed as
        // Turbo, the button would be stuck there.
        if self.applied == Some(FanMode::TurboBoost) && raw == FanMode::Boost as u8 {
            self.end_trial("mode button pressed");
            log::info!("mode button: Gaming (the firmware left Turbo as 0x40)");
            self.applied = Some(FanMode::Boost);
            return self.switch_to(Mode::Gaming);
        }
        // The laptop's mode button and fan key write this register themselves. The firmware's
        // turbo (0x10) and boost (0x40) both mean Turbo, which then writes its own value.
        match FanMode::from_raw(raw) {
            Some(m) => {
                let mode = Mode::from_fan_mode(m);
                self.end_trial("mode changed by other software");
                log::info!(
                    "mode changed to {} by the mode button or other software; following it",
                    mode.name()
                );
                // Already in the register: recorded, so it is not written again, then the rest of
                // the mode (its fan setting and lighting) follows as for a choice in the app.
                self.applied = Some(m);
                self.switch_to(mode);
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

    /// The mode button was pressed. With custom fan tables on, the firmware only reports the
    /// press; otherwise it has also stepped the fan mode itself, which the register shows.
    fn mode_button(&mut self) {
        let raw = match self.ec.read(ReadReg::FanMode) {
            Ok(r) => r,
            Err(e) => return self.warn(format!("mode button: could not read the fan mode: {e}")),
        };
        if self.applied.is_some_and(|a| a as u8 != raw) {
            return self.changed_elsewhere(raw);
        }
        // Without the manual-control bit the firmware steps the mode itself, perhaps a moment
        // after the event: then the next sensor round sees it, and stepping here would step twice.
        match self.ec.read(ControlBit::Manual.register()) {
            Ok(v) if ControlBit::Manual.is_set(v) => {}
            Ok(_) => return,
            Err(e) => return self.warn(format!("mode button: could not read the control bits: {e}")),
        }
        let mode = self.settings.mode.button_next();
        self.end_trial("mode button pressed");
        log::info!("mode button: {}", mode.name());
        self.switch_to(mode);
    }

    /// Lets fan table jobs stop early while commands wait (counted in `waiting`).
    pub fn interrupt_with(&mut self, waiting: std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        self.fans.interrupt_with(waiting);
    }

    /// Work a command left for after its reply: the fan step and the lighting of a new mode.
    pub fn finish(&mut self) {
        if std::mem::take(&mut self.fans_due) {
            self.step_fans(None);
        }
        if std::mem::take(&mut self.lighting_due) {
            self.apply_lighting();
        }
    }

    /// What the service is doing now.
    pub fn status(&self) -> Status {
        Status {
            version: env!("CARGO_PKG_VERSION").into(),
            mode: self.settings.mode,
            safety: self.rules.verdict(),
            reading: self.last,
            warnings: self.warnings.iter().cloned().collect(),
            uptime_s: self.started.elapsed().as_secs(),
            fans: FanStatus {
                control: self.settings.fans.get(self.settings.mode).cloned().unwrap_or_default(),
                active: self.fans.active(),
                applying: self.fans.busy(),
                floor_percent: self.fans.floors(),
                targets: self.fans.targets(),
                trial_left_s: self
                    .trial
                    .as_ref()
                    .map(|t| t.until.saturating_duration_since(Instant::now()).as_secs()),
            },
        }
    }

    /// Publishes what clients may read without waiting for the loop.
    pub fn publish(&self, board: &Mutex<Board>) {
        let mut b = board.lock().unwrap_or_else(|e| e.into_inner());
        b.status = Some(self.status());
        b.settings = Some(self.settings.clone());
        b.history.clone_from(&self.history);
    }

    pub fn handle(&mut self, request: Request) -> Reply {
        match request {
            Request::Status => Reply::Status(Box::new(self.status())),
            Request::ModeButton => {
                self.mode_button();
                Reply::Done { message: self.mode_message() }
            }
            Request::SetMode { mode } => {
                self.choose(mode);
                Reply::Done { message: self.mode_message() }
            }
            Request::Reset => {
                self.end_trial("reset");
                self.fans_off();
                if let Err(e) = fan::firmware_automatic(&self.ec) {
                    return Reply::Error { message: format!("could not switch custom curves off: {e}") };
                }
                self.settings.fans.quiet = FanControl::Auto;
                self.choose(Mode::Quiet);
                Reply::Done {
                    message: format!(
                        "firmware automatic (Quiet fan setting cleared). {}",
                        self.mode_message()
                    ),
                }
            }
            Request::SetFans { mode, control, trial } => self.set_fans(mode, control, trial),
            Request::KeepFans => match self.trial.take() {
                Some(t) => {
                    self.save_settings();
                    log::info!("fan setting for {} kept", t.mode.name());
                    Reply::Done { message: format!("fan setting for {} kept", t.mode.name()) }
                }
                None => Reply::Error { message: "no fan setting is on trial".into() },
            },
            Request::SetLighting { mode, lighting } => {
                if let Err(e) = lighting.check() {
                    return Reply::Error { message: e };
                }
                let lights = &mut self.settings.lighting;
                // Whether this is the lighting the lights show now.
                let in_use = match mode {
                    None => !lights.per_mode,
                    Some(m) => lights.per_mode && m == self.settings.mode,
                };
                let what = match mode {
                    None => {
                        lights.all = Some(lighting);
                        "lighting for all modes".to_string()
                    }
                    Some(m) => {
                        lights.set(m, lighting);
                        format!("lighting for {}", m.name())
                    }
                };
                self.save_settings();
                if in_use {
                    self.preview = None;
                    self.lighting_due = true;
                }
                Reply::Done { message: format!("{what} saved") }
            }
            Request::SetLightingPerMode { on } => {
                self.settings.lighting.set_per_mode(on);
                self.save_settings();
                self.preview = None;
                self.lighting_due = true;
                log::info!("lighting per mode {}", if on { "on" } else { "off" });
                Reply::Done {
                    message: if on { "each mode has its own lighting" } else { "one lighting for all modes" }
                        .into(),
                }
            }
            Request::PreviewLighting { lighting } => {
                if let Some(Err(e)) = lighting.as_ref().map(Lighting::check) {
                    return Reply::Error { message: e };
                }
                if lighting != self.preview {
                    match (self.preview.is_some(), lighting.is_some()) {
                        (false, true) => log::info!("previewing a lighting being edited"),
                        (true, false) => log::info!("lighting preview ended"),
                        _ => {}
                    }
                    self.preview = lighting;
                    self.lighting_due = true;
                }
                Reply::Done { message: "preview".into() }
            }

            Request::History { since } => Reply::History {
                samples: self.history.iter().filter(|r| since.is_none_or(|s| r.time > s)).copied().collect(),
            },
            // What is in force now, including a setting on trial.
            Request::Settings => Reply::Settings(Box::new(self.settings.clone())),
        }
    }

    fn set_fans(&mut self, mode: Mode, control: FanControl, trial: bool) -> Reply {
        if let Err(e) = control.check(mode) {
            return Reply::Error { message: e };
        }
        self.end_trial("a new fan setting");
        let previous = self.settings.fans.get(mode).cloned().unwrap_or_default();
        let active = mode == self.settings.mode;
        if trial && active {
            self.trial = Some(Trial { until: Instant::now() + Duration::from_secs(TRIAL_S), mode, previous });
        }
        self.settings.fans.set(mode, control.clone());
        self.save_settings();
        if !active {
            return Reply::Done {
                message: format!(
                    "fan setting for {} saved; it applies when that mode is chosen",
                    mode.name()
                ),
            };
        }
        self.fans.retry_now();
        self.step_fans(None);
        let applied = control == FanControl::Auto || (self.fans.active() && !self.fans.busy());
        let mut message = match (applied, self.rules.verdict()) {
            (true, _) => format!("fan setting for {} applied", mode.name()),
            (false, Verdict::Normal) if self.fans.busy() => {
                "saved; being applied (a few seconds, or about 20 s when the whole table is loaded)".into()
            }
            (false, Verdict::FullSpeed(_)) => {
                "saved; the fans stay at full speed until the safety rule ends".into()
            }
            (false, _) => "saved, but not applied yet (see status)".into(),
        };
        if self.trial.is_some() {
            message.push_str(&format!(
                ". On trial: undone in {TRIAL_S} s after it is applied unless kept (lapwind-cli keep)"
            ));
        }
        Reply::Done { message }
    }

    fn choose(&mut self, mode: Mode) {
        log::info!("mode {} chosen", mode.name());
        self.switch_to(mode);
    }

    /// Everything a mode change does: the fan mode, the mode's fan setting, and its own lighting
    /// when per-mode lighting is on. It also ends a lighting preview.
    fn switch_to(&mut self, mode: Mode) {
        if self.trial.as_ref().is_some_and(|t| t.mode != mode) {
            self.end_trial("another mode chosen");
        }
        self.settings.mode = mode;
        self.hold_off = false;
        self.refused_until = None;
        self.save_settings();
        self.apply_fan_mode();
        self.fans.retry_now();
        // The rest right after the reply: the mode light changes with the register, and a
        // table job or the keyboard (up to a few hundred ms) need not hold the answer back.
        self.fans_due = true;
        self.lighting_due = self.settings.lighting.per_mode || self.preview.is_some();
        if self.preview.take().is_some() {
            log::info!("lighting preview ended by the mode change");
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use lapwind_core::ec::fake::FakeController;

    const CURVES: u16 = 0x7C6;
    const MODE: u16 = 0x751;
    const FAN1_FLOOR: u16 = 0xF20;
    const FAN2_FLOOR: u16 = 0xF50;

    /// A laptop at these temperatures, both fans turning at 2400 rpm and 40%.
    fn laptop(cpu: u8, gpu: u8) -> FakeController {
        let f = FakeController::new(&[(0x78E, 0x68), (0x75B, 80), (0x75C, 80)]);
        temps(&f, cpu, gpu);
        fan_rpm(&f, 1, 2400);
        fan_rpm(&f, 2, 2400);
        f
    }

    fn temps(f: &FakeController, cpu: u8, gpu: u8) {
        f.set(0x43E, cpu);
        f.set(0x44F, gpu);
    }

    fn fan_rpm(f: &FakeController, fan: u8, rpm: u16) {
        let [hi, lo] = rpm.to_be_bytes();
        let base = if fan == 1 { 0x464 } else { 0x46C };
        f.set(base, hi);
        f.set(base + 1, lo);
    }

    /// Quiet with both fans linked to a curve from the hotter chip.
    const QUIET_CURVE: &str = "mode = \"quiet\"\n\n[fans.quiet]\ncontrol = \"curve\"\nsource = \"hotter\"\ncurve = [[50, 30], [70, 60]]\n";

    /// A controller in Quiet with both fans linked to a curve from the hotter chip.
    fn running(f: &FakeController, name: &str) -> Controller {
        running_with(f, name, QUIET_CURVE)
    }

    fn running_with(f: &FakeController, name: &str, settings: &str) -> Controller {
        let dir = std::env::temp_dir().join(format!("lapwind-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        std::fs::write(&path, settings).unwrap();
        let mut c = Controller::start(f.ec().unwrap(), path, TableUpdate::InPlace, false);
        settle(&mut c);
        assert_eq!(f.get(CURVES) & 0x04, 0x04, "custom curves not switched on at start");
        c
    }

    /// Ticks until no table job is under way (a whole new table takes about 37 ticks).
    fn settle(c: &mut Controller) {
        for _ in 0..60 {
            c.tick();
            if !c.fans.busy() {
                return;
            }
        }
        panic!("table job still under way after 60 ticks");
    }

    fn ticks(c: &mut Controller, n: usize) {
        for _ in 0..n {
            c.tick();
        }
    }

    /// T-SVC-04: when a safety rule calls for full speed, custom tables must be switched off
    /// first (they could hold the fans back), and loaded again only once the rule ends.
    #[test]
    fn safety_rules_switch_custom_tables_off() {
        let f = laptop(55, 50);
        let mut c = running(&f, "safety");
        ticks(&mut c, 3);

        // Overheat: curves off before full speed.
        temps(&f, 92, 60);
        let start = f.writes().len();
        ticks(&mut c, 2);
        let w = f.writes()[start..].to_vec();
        let off = w.iter().position(|&(a, v)| a == CURVES && v & 0x04 == 0).expect("curves not switched off");
        let boost = w.iter().position(|&(a, v)| a == MODE && v == 0x40).expect("no full speed");
        assert!(off < boost, "full speed set while the custom tables were still on: {w:?}");
        ticks(&mut c, 20);
        assert_eq!(f.get(CURVES) & 0x04, 0, "custom tables back on during full speed");

        // Cooled for ten readings: Quiet and the curve again, once the table is loaded.
        temps(&f, 60, 55);
        ticks(&mut c, 11);
        settle(&mut c);
        assert_eq!((f.get(MODE), f.get(CURVES) & 0x04), (0xA0, 0x04));

        // A fan that stops while asked to turn: the same.
        fan_rpm(&f, 2, 0);
        ticks(&mut c, 25);
        assert_eq!((f.get(MODE), f.get(CURVES) & 0x04), (0x40, 0x00));
        fan_rpm(&f, 2, 4700);
        ticks(&mut c, 11);
        settle(&mut c);
        assert_eq!((f.get(MODE), f.get(CURVES) & 0x04), (0xA0, 0x04));

        // Unreadable temperatures for a minute: the firmware's own table, not the custom one.
        f.stick(0x43E, 0);
        ticks(&mut c, 61);
        assert_eq!(f.get(CURVES) & 0x04, 0);

        // Stopping hands back.
        drop(c);
        assert_eq!((f.get(MODE), f.get(CURVES) & 0x04), (0x00, 0x00));
    }

    /// T-SVC-05: linked fans must follow the hotter chip, although the firmware runs each fan
    /// from its own chip: a hot GPU must raise fan 1's table too, and a cool one let it fall back.
    #[test]
    fn linked_fans_follow_the_hotter_chip() {
        let f = laptop(50, 50);
        let mut c = running(&f, "linked");
        ticks(&mut c, 12);
        assert_eq!((f.get(FAN1_FLOOR), f.get(FAN2_FLOOR)), (60, 60));

        // GPU at 75 C, CPU cool: the curve asks 60% at 75 C, on both fans.
        temps(&f, 50, 75);
        ticks(&mut c, 12);
        assert_eq!((f.get(FAN1_FLOOR), f.get(FAN2_FLOOR)), (120, 120));

        // 69 C is within the 3 C hysteresis: stays. 60 C: back down.
        temps(&f, 50, 69);
        ticks(&mut c, 12);
        assert_eq!(f.get(FAN1_FLOOR), 120);
        // 60 C: back down, gently (a tick is a second here): never more than 5% (10 steps of
        // duty) in any 10 s.
        temps(&f, 50, 60);
        let mut seen = vec![f.get(FAN1_FLOOR)];
        for _ in 0..90 {
            c.tick();
            seen.push(f.get(FAN1_FLOOR));
        }
        for w in seen.windows(11) {
            assert!(w[0].saturating_sub(w[10]) <= 10, "fell too fast: {w:?}");
        }
        assert_eq!((f.get(FAN1_FLOOR), f.get(FAN2_FLOOR)), (60, 60));
    }
    /// T-SVC-06: a table load must not block the control loop (test 5: 33-39 s per load at about
    /// 150 ms a call): every tick and every request makes a bounded number of controller calls,
    /// requests are answered at once, and the safety rules act while a load is under way.
    #[test]
    fn table_loads_do_not_block_the_loop() {
        use lapwind_core::{
            control::{CurveSetup, Source},
            curve::{Curve, Point},
        };
        let curve = |p: &[(u8, u8)]| {
            FanControl::Curve(CurveSetup {
                linked: true,
                source: Source::Hotter,
                curve: Curve(p.iter().map(|&(t, s)| Point(t, s)).collect()),
                gpu_curve: None,
                fan2: None,
            })
        };
        // Snapshot (11 calls) + one share of a table job (8) + the mode, if it needs writing.
        const MOST_PER_TICK: usize = 20;
        let f = laptop(55, 50);
        let mut c = running(&f, "loop");

        // A curve with other steps: a whole new table, so a full load.
        let before = f.calls();
        let reply = c.handle(Request::SetFans {
            mode: Mode::Quiet,
            control: curve(&[(45, 35), (65, 55)]),
            trial: false,
        });
        assert!(f.calls() - before <= MOST_PER_TICK, "{} calls in one request", f.calls() - before);
        assert!(matches!(&reply, Reply::Done { message } if message.contains("being applied")), "{reply:?}");
        let mut most = 0;
        let mut n = 0;
        while c.fans.busy() {
            let before = f.calls();
            c.tick();
            most = most.max(f.calls() - before);
            n += 1;
            assert!(n < 60, "load not finished after 60 ticks");
        }
        assert!(most <= MOST_PER_TICK, "{most} calls in one tick");
        // The earlier load left the tables known, so only the changed bytes are read and written,
        // but still over several ticks.
        assert!(n > 2, "the load was not spread over ticks ({n})");
        assert_eq!(f.get(CURVES) & 0x04, 0x04);

        // Another full load, and an overheat part-way through: full speed within two readings,
        // and the load is dropped, not finished.
        c.handle(Request::SetFans { mode: Mode::Quiet, control: curve(&[(50, 30), (70, 60)]), trial: false });
        ticks(&mut c, 3);
        assert!(c.fans.busy());
        temps(&f, 92, 60);
        ticks(&mut c, 2);
        assert_eq!((f.get(MODE), f.get(CURVES) & 0x04), (0x40, 0x00));
        assert!(!c.fans.busy());
        ticks(&mut c, 8);
        assert_eq!(f.get(CURVES) & 0x04, 0x00, "custom tables back on during full speed");
    }
}

#[cfg(test)]
mod mode_button_tests {
    use super::*;
    use lapwind_core::ec::fake::FakeController;

    const MODE: u16 = 0x751;
    const CURVES: u16 = 0x7C6;

    fn laptop() -> FakeController {
        let f = FakeController::new(&[(0x78E, 0x68), (0x75B, 80), (0x75C, 80)]);
        f.set(0x43E, 55);
        f.set(0x44F, 50);
        for base in [0x464, 0x46C] {
            f.set(base, 0x09);
            f.set(base + 1, 0x60);
        }
        f
    }

    fn start(f: &FakeController, name: &str) -> Controller {
        let dir = std::env::temp_dir().join(format!("lapwind-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        std::fs::write(
            &path,
            "mode = \"quiet\"\n\n[fans.quiet]\ncontrol = \"curve\"\nsource = \"hotter\"\ncurve = [[50, 30], [70, 60]]\n\n\
             [fans.gaming]\ncontrol = \"target\"\ncpu_c = 75\ngpu_c = 70\nlinked = true\n",
        )
        .unwrap();
        let mut c = Controller::start(f.ec().unwrap(), path, TableUpdate::InPlace, false);
        settle(&mut c);
        c
    }

    /// Ticks until no table job is under way; returns the ticks it took.
    fn settle(c: &mut Controller) -> usize {
        for n in 1..=80 {
            c.tick();
            if !c.fans.busy() {
                return n;
            }
        }
        panic!("table job still under way after 80 ticks");
    }

    fn ticks(c: &mut Controller, n: usize) {
        for _ in 0..n {
            c.tick();
        }
    }

    fn status(c: &mut Controller) -> Status {
        match c.handle(Request::Status) {
            Reply::Status(s) => *s,
            r => panic!("{r:?}"),
        }
    }

    /// T-SVC-07: each mode must write the value the laptop's mode button uses for it, so the
    /// mode light and the app agree (seen twice: Gaming and Turbo, then Quiet and Gaming, were
    /// swapped); Turbo must be both fans at 100% (requirement F2, lost once).
    /// Every mode change after Turbo must leave full speed.
    #[test]
    fn modes_write_the_mode_buttons_values() {
        let f = laptop();
        let mut c = start(&f, "values");
        let modes = [
            (Mode::Gaming, 0x00),
            (Mode::Turbo, 0x50),
            (Mode::Quiet, 0xA0),
            (Mode::Turbo, 0x50),
            (Mode::Gaming, 0x00),
        ];
        for (mode, raw) in modes {
            c.handle(Request::SetMode { mode });
            ticks(&mut c, 2);
            assert_eq!(f.get(MODE), raw, "{}", mode.name());
        }
    }

    /// T-SVC-08: with custom fan tables off, the mode button writes the register itself. The
    /// service must follow it whole (the mode and that mode's fan setting) and never write its
    /// old mode back, or the light and the fans disagree (seen in use).
    #[test]
    fn follows_the_mode_button() {
        let f = laptop();
        let mut c = start(&f, "button");
        ticks(&mut c, 3);

        // The button's order from Quiet (0xA0): the firmware's turbo (0x10), followed as Turbo,
        // which then writes its own full-speed value.
        f.set(MODE, 0x10);
        ticks(&mut c, 3);
        settle(&mut c);
        assert_eq!(status(&mut c).mode.name(), "Turbo");
        assert_eq!(f.get(CURVES) & 0x04, 0, "custom tables still on in Turbo");
        assert_eq!(f.get(MODE), 0x50, "Turbo not at full speed");

        // Then Gaming (0x00): Gaming's targets take over.
        f.set(MODE, 0x00);
        ticks(&mut c, 3);
        settle(&mut c);
        let s = status(&mut c);
        assert_eq!(s.mode.name(), "Gaming");
        assert!(s.fans.targets.is_some(), "Gaming's targets not in use");
        assert_eq!(f.get(MODE), 0x00, "old mode written back");

        // Then Quiet (0xA0): the curve again.
        f.set(MODE, 0xA0);
        ticks(&mut c, 3);
        settle(&mut c);
        assert_eq!(status(&mut c).mode.name(), "Quiet");
        assert_eq!(f.get(CURVES) & 0x04, 0x04, "Quiet's curve not loaded again");

        // The fan key's full speed (0x40): followed as Turbo.
        f.set(MODE, 0x40);
        ticks(&mut c, 3);
        assert_eq!((status(&mut c).mode.name(), f.get(MODE)), ("Turbo", 0x50));

        // The button from Turbo (0x50) leaves 0x40 (T-HW-08): that is Gaming next, not Turbo again.
        f.set(MODE, 0x40);
        ticks(&mut c, 3);
        assert_eq!((status(&mut c).mode.name(), f.get(MODE)), ("Gaming", 0x00), "button stuck in Turbo");
    }

    /// T-SVC-09: with custom fan tables on (manual-control bit set), the firmware only reports a
    /// press of the mode button and leaves the register alone; unhandled, the button does nothing
    /// (seen 2026-12-15). With the bit clear the firmware steps the register itself, so the press
    /// must not step it a second time, even if the event comes before the register changes.
    #[test]
    fn steps_the_mode_on_a_reported_button_press() {
        const MANUAL: u16 = 0x741;
        let f = laptop();
        let mut c = start(&f, "press");
        ticks(&mut c, 3);
        let press = |c: &mut Controller| {
            c.handle(Request::ModeButton);
            ticks(c, 2);
            settle(c);
        };

        // Quiet has a curve, so the bit is set: Lapwind steps to Turbo.
        assert_eq!(f.get(MANUAL) & 0x01, 0x01);
        press(&mut c);
        assert_eq!((status(&mut c).mode.name(), f.get(MODE)), ("Turbo", 0x50));

        // Turbo has no tables, so the bit is clear: the event alone changes nothing ...
        assert_eq!(f.get(MANUAL) & 0x01, 0x00);
        press(&mut c);
        assert_eq!((status(&mut c).mode.name(), f.get(MODE)), ("Turbo", 0x50), "stepped twice");
        // ... and the firmware's own step is followed.
        f.set(MODE, 0x00);
        press(&mut c);
        assert_eq!((status(&mut c).mode.name(), f.get(MODE)), ("Gaming", 0x00));

        // Gaming's targets set the bit again: Lapwind steps to Quiet.
        assert_eq!(f.get(MANUAL) & 0x01, 0x01);
        press(&mut c);
        assert_eq!((status(&mut c).mode.name(), f.get(MODE)), ("Quiet", 0xA0));
    }

    /// T-SVC-10: switching back to a mode whose fan tables Lapwind already wrote must not read
    /// all 96 table bytes again (about 40 s of "Applying" in use, seen 2026-12-15); and tables
    /// changed behind Lapwind's back must still be caught before custom curves go on.
    #[test]
    fn switching_back_only_spot_checks_known_tables() {
        let f = laptop();
        let mut c = start(&f, "known");
        c.handle(Request::SetMode { mode: Mode::Turbo });
        ticks(&mut c, 2);
        let before = f.calls();
        c.handle(Request::SetMode { mode: Mode::Quiet });
        let ticked = settle(&mut c);
        // Each tick reads the sensors (10 calls); the load itself must be far under 96 reads.
        let load = f.calls() - before - 10 * ticked;
        assert!(load < 30, "{load} controller calls to switch back");
        assert_eq!(f.get(CURVES) & 0x04, 0x04);

        // Something rewrites the tables while curves are off: the load checks every byte.
        c.handle(Request::SetMode { mode: Mode::Turbo });
        ticks(&mut c, 2);
        let table: Vec<u8> = (0..96).map(|i| f.get(0xF00 + i)).collect();
        for (i, v) in (0u16..).zip(&table) {
            f.set(0xF00 + i, v ^ 0x01);
        }
        c.handle(Request::SetMode { mode: Mode::Quiet });
        settle(&mut c);
        for (i, v) in (0u16..).zip(&table) {
            assert_eq!(f.get(0xF00 + i), *v, "table byte {i} not corrected");
        }
    }
}
