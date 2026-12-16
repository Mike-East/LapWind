//! Messages between the service and its clients (the app and the command-line tool): one JSON
//! object per line over a local pipe. Types only; the programs do the I/O.

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    control::FanControl,
    fan::Mode,
    safety::Verdict,
    settings::{Lighting, Settings},
    target::ChipState,
};

/// The pipe's name: `\\.\pipe\lapwind` on Windows.
pub const PIPE_NAME: &str = "lapwind";

/// The pipe to use: [`PIPE_NAME`], or `LAPWIND_PIPE` when set, so a demo service and its clients
/// can run beside a real one.
pub fn pipe_name() -> String {
    std::env::var("LAPWIND_PIPE").unwrap_or_else(|_| PIPE_NAME.into())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Status,
    SetMode {
        mode: Mode,
    },
    /// Saves a lighting: the one for every mode (`mode` is `None`), or one mode's own, used while
    /// per-mode lighting is on. Shown at once if it is the lighting in use.
    SetLighting {
        mode: Option<Mode>,
        lighting: Lighting,
    },
    /// Turns per-mode lighting (an advanced choice) on or off. Turning it on starts every mode
    /// without its own lighting as a copy of the lighting for every mode.
    SetLightingPerMode {
        on: bool,
    },
    /// Shows a lighting on the keyboard and light bar without saving it, while it is being
    /// edited; `None` goes back to the lighting in use. A mode change also ends it.
    PreviewLighting {
        lighting: Option<Lighting>,
    },
    /// Readings newer than `since` (seconds since 1970), or the whole last hour.
    History {
        since: Option<u64>,
    },
    /// Firmware automatic in Quiet: the state to return to when anything is in doubt.
    Reset,
    /// What the fans do in a mode. With `trial`, and the mode active, the change is undone after
    /// [`TRIAL_S`] seconds unless [`Request::KeepFans`] arrives first.
    SetFans {
        mode: Mode,
        control: FanControl,
        trial: bool,
    },
    KeepFans,
    /// Every mode's stored settings, as in force now (a setting on trial included).
    Settings,
    /// The laptop's mode button was pressed. Sent by the service to itself, never over the pipe.
    #[serde(skip)]
    ModeButton,
}

/// How long a fan change on trial lasts before it is undone.
pub const TRIAL_S: u64 = 30;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum Reply {
    Status(Box<Status>),
    History { samples: Vec<Reading> },
    Settings(Box<Settings>),
    Done { message: String },
    Error { message: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    /// The mode chosen by the user.
    pub mode: Mode,
    /// What the safety rules require at the moment.
    pub safety: Verdict,
    pub reading: Option<Reading>,
    /// Most recent last.
    pub warnings: Vec<Warning>,
    pub uptime_s: u64,
    pub fans: FanStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FanStatus {
    /// The setting for the chosen mode.
    pub control: FanControl,
    /// Custom tables loaded and switched on.
    pub active: bool,
    /// Tables being loaded or changed.
    pub applying: bool,
    /// The lowest speed each fan's table now allows, percent.
    pub floor_percent: Option<[u8; 2]>,
    /// CPU and GPU, under target temperatures.
    pub targets: Option<[ChipState; 2]>,
    /// Seconds left before a change on trial is undone.
    pub trial_left_s: Option<u64>,
}

/// One set of readings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    /// Seconds since 1970.
    pub time: u64,
    pub cpu_c: u8,
    pub gpu_c: u8,
    pub fan_rpm: [u16; 2],
    pub fan_percent: [u8; 2],
    /// The controller's fan mode register.
    pub fan_mode_raw: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Warning {
    /// Seconds since 1970.
    pub time: u64,
    pub text: String,
}

/// One line, ending in a newline.
pub fn encode<T: Serialize>(message: &T) -> String {
    let mut line = serde_json::to_string(message).unwrap_or_else(|e| {
        serde_json::to_string(&Reply::Error { message: format!("could not encode the reply: {e}") })
            .unwrap_or_default()
    });
    line.push('\n');
    line
}

pub fn decode<T: DeserializeOwned>(line: &str) -> Result<T, String> {
    serde_json::from_str(line.trim()).map_err(|e| format!("not understood: {e}"))
}
