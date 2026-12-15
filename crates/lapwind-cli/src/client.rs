//! Commands that talk to the Lapwind service over its pipe.

use std::io::{self, BufRead, BufReader, Write};

use interprocess::local_socket::{GenericNamespaced, Stream, prelude::*};
use lapwind_core::{
    Error, Result, Rgb,
    ec::{Ec, FanMode},
    fan::{self, Mode},
    keyboard::{Direction, PaletteColour},
    protocol::{PIPE_NAME, Reading, Reply, Request, decode, encode},
    safety::{Reason, Verdict},
    settings::{KeyboardLight, LightbarLight, Lighting},
};

use crate::EffectArg;

#[derive(clap::Args)]
pub struct LightingArgs {
    /// The mode this lighting belongs to
    mode: Mode,
    /// Keyboard: off, or one colour (RRGGBB or a name such as red)
    #[arg(long, conflicts_with = "keyboard_effect")]
    keyboard: Option<String>,
    /// Keyboard: a built-in effect instead of one colour
    #[arg(long, value_enum)]
    keyboard_effect: Option<EffectArg>,
    /// Keyboard brightness, 0-50
    #[arg(long, default_value_t = 25)]
    brightness: u8,
    /// Light bar: off, rainbow, or a colour
    #[arg(long)]
    lightbar: Option<String>,
    /// Leave the lighting alone in this mode
    #[arg(long, conflicts_with_all = ["keyboard", "keyboard_effect", "lightbar"])]
    clear: bool,
}

enum Failure {
    /// Nothing is listening.
    NotRunning,
    Other(String),
}

fn ask(request: &Request) -> std::result::Result<Reply, Failure> {
    let name = PIPE_NAME.to_ns_name::<GenericNamespaced>().map_err(|e| Failure::Other(e.to_string()))?;
    let stream = Stream::connect(name).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => Failure::NotRunning,
        io::ErrorKind::PermissionDenied => Failure::Other(
            "the service refused the connection: run this from a terminal opened with \"Run as administrator\"".into(),
        ),
        _ => Failure::Other(format!("could not reach the service: {e}")),
    })?;
    let mut reader = BufReader::new(stream);
    let talk = |r: &mut BufReader<Stream>| -> io::Result<String> {
        r.get_mut().write_all(encode(request).as_bytes())?;
        let mut line = String::new();
        r.read_line(&mut line)?;
        Ok(line)
    };
    let line =
        talk(&mut reader).map_err(|e| Failure::Other(format!("lost the connection to the service: {e}")))?;
    decode(&line).map_err(Failure::Other)
}

/// Sends a request; a service-side error becomes this program's error.
fn request(r: &Request) -> Result<Reply> {
    match ask(r) {
        Ok(Reply::Error { message }) => Err(Error::Platform(format!("the service says: {message}"))),
        Ok(reply) => Ok(reply),
        Err(Failure::NotRunning) => Err(Error::Platform(
            "the Lapwind service is not running (start it with: lapwind-service --console)".into(),
        )),
        Err(Failure::Other(m)) => Err(Error::Platform(m)),
    }
}

fn done(r: &Request) -> Result<()> {
    if let Reply::Done { message } = request(r)? {
        println!("{message}");
    }
    Ok(())
}

pub fn status() -> Result<()> {
    let Reply::Status(s) = request(&Request::Status)? else {
        return Err(Error::Platform("unexpected reply from the service".into()));
    };
    let safety = match s.safety {
        Verdict::Normal => "normal".to_string(),
        Verdict::FullSpeed(Reason::Overheat) => "FULL SPEED: a chip reached 90 C".to_string(),
        Verdict::FullSpeed(Reason::BadReadings) => "FULL SPEED: temperatures cannot be read".to_string(),
        Verdict::FirmwareOnly(_) => "firmware in charge: temperatures cannot be read".to_string(),
    };
    println!("Lapwind service {}, running {} min", s.version, s.uptime_s / 60);
    println!("mode: {} | safety: {safety}", s.mode.name());
    match s.reading {
        Some(r) => println!("{}", reading_line(&r)),
        None => println!("no readings yet"),
    }
    if !s.warnings.is_empty() {
        println!("recent warnings:");
        let now = s.reading.map(|r| r.time).unwrap_or(0);
        for w in &s.warnings {
            println!("  {} min ago: {}", now.saturating_sub(w.time) / 60, w.text);
        }
    }
    Ok(())
}

fn reading_line(r: &Reading) -> String {
    let mode = match FanMode::from_raw(r.fan_mode_raw) {
        Some(m) => Mode::from_fan_mode(m).name().to_string(),
        None => format!("0x{:02X}", r.fan_mode_raw),
    };
    format!(
        "CPU {} C | GPU {} C | fan 1 {} rpm ({}%) | fan 2 {} rpm ({}%) | controller {mode}",
        r.cpu_c, r.gpu_c, r.fan_rpm[0], r.fan_percent[0], r.fan_rpm[1], r.fan_percent[1]
    )
}

pub fn mode(mode: Mode) -> Result<()> {
    done(&Request::SetMode { mode })
}

pub fn history(minutes: u64) -> Result<()> {
    let Reply::History { samples } = request(&Request::History { since: None })? else {
        return Err(Error::Platform("unexpected reply from the service".into()));
    };
    let Some(last) = samples.last().map(|r| r.time) else {
        println!("no readings kept yet");
        return Ok(());
    };
    for r in samples.iter().filter(|r| r.time + minutes * 60 > last) {
        println!("{:>4} s ago  {}", last - r.time, reading_line(r));
    }
    Ok(())
}

pub fn lighting(a: LightingArgs) -> Result<()> {
    let lighting = if a.clear {
        None
    } else {
        let keyboard = match (a.keyboard.as_deref(), a.keyboard_effect) {
            (Some("off"), _) => Some(KeyboardLight::Off),
            (Some(c), _) => Some(KeyboardLight::Colour { colour: colour(c)?, brightness: a.brightness }),
            (None, Some(e)) => Some(KeyboardLight::Effect {
                effect: e.into(),
                brightness: a.brightness,
                speed: 5,
                colour: PaletteColour::Random,
                direction: Direction::Right,
            }),
            (None, None) => None,
        };
        let lightbar = match a.lightbar.as_deref() {
            Some("off") => Some(LightbarLight::Off),
            Some("rainbow") => Some(LightbarLight::Rainbow),
            Some(c) => Some(LightbarLight::Colour { colour: colour(c)? }),
            None => None,
        };
        if keyboard.is_none() && lightbar.is_none() {
            return Err(Error::Platform(
                "give --keyboard, --keyboard-effect or --lightbar, or --clear".into(),
            ));
        }
        Some(Lighting { keyboard, lightbar })
    };
    done(&Request::SetLighting { mode: a.mode, lighting })
}

fn colour(s: &str) -> Result<Rgb> {
    s.parse().map_err(|e: String| Error::Platform(format!("colour '{s}': {e}")))
}

/// Through the service if it is running, otherwise directly.
pub fn reset() -> Result<()> {
    match ask(&Request::Reset) {
        Ok(Reply::Done { message }) => {
            println!("{message}");
            Ok(())
        }
        Ok(Reply::Error { message }) => Err(Error::Platform(format!("the service says: {message}"))),
        Ok(_) => Err(Error::Platform("unexpected reply from the service".into())),
        Err(Failure::Other(m)) => Err(Error::Platform(m)),
        Err(Failure::NotRunning) => {
            let ec = Ec::open()?;
            fan::firmware_automatic(&ec)?;
            fan::set_mode(&ec, FanMode::Normal)?;
            println!("service not running; reset directly: firmware automatic, controller normal mode");
            Ok(())
        }
    }
}
