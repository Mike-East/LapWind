//! Commands that talk to the Lapwind service over its pipe.

use std::io::{self, BufRead, BufReader, Write};

use interprocess::local_socket::{GenericNamespaced, Stream, prelude::*};
use lapwind_core::{
    Error, Result, Rgb,
    control::{CurveSetup, FanControl, FanRule, Source},
    curve::{Curve, Point},
    ec::{Ec, FanMode},
    fan::{self, Mode},
    keyboard::{Direction, PaletteColour},
    protocol::{PIPE_NAME, Reading, Reply, Request, decode, encode},
    safety::{Reason, Verdict},
    settings::{KeyboardLight, LightbarLight, Lighting},
    target::Targets,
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

pub fn status(json: bool) -> Result<()> {
    let Reply::Status(s) = request(&Request::Status)? else {
        return Err(Error::Platform("unexpected reply from the service".into()));
    };
    if json {
        print!("{}", encode(&*s));
        return Ok(());
    }
    let safety = match s.safety {
        Verdict::Normal => "normal".to_string(),
        Verdict::FullSpeed(Reason::Overheat) => "FULL SPEED: a chip reached 90 C".to_string(),
        Verdict::FullSpeed(Reason::BadReadings) => "FULL SPEED: temperatures cannot be read".to_string(),
        Verdict::FullSpeed(Reason::FanStalled) => "FULL SPEED: a fan is far slower than asked".to_string(),
        Verdict::FirmwareOnly(_) => "firmware in charge: temperatures cannot be read".to_string(),
    };
    println!("Lapwind service {}, running {} min", s.version, s.uptime_s / 60);
    println!("mode: {} | safety: {safety}", s.mode.name());
    match s.reading {
        Some(r) => println!("{}", reading_line(&r)),
        None => println!("no readings yet"),
    }
    println!("{}", fans_line(&s.fans));
    if let Some(chips) = s.fans.targets {
        for (name, c) in ["CPU", "GPU"].iter().zip(chips) {
            let note =
                if c.unreachable { " (NOT REACHABLE: fans at full speed and still above)" } else { "" };
            println!(
                "  {name}: target {} C, now {:.1} C, asking {:.0}%{note}",
                c.target_c, c.temp_c, c.demand
            );
        }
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

fn fans_line(f: &lapwind_core::protocol::FanStatus) -> String {
    let what = match &f.control {
        FanControl::Auto => "firmware automatic".to_string(),
        FanControl::Curve(c) => format!(
            "curve from {}{}",
            source_name(c.source),
            if c.linked { ", fans linked" } else { ", fans separate" }
        ),
        FanControl::Target(t) => format!(
            "targets CPU {} C, GPU {} C, fans {}",
            t.cpu_c,
            t.gpu_c,
            if t.linked { "linked" } else { "separate" }
        ),
    };
    let state = match (f.active, f.floor_percent, &f.control) {
        (_, _, FanControl::Auto) => String::new(),
        (true, Some([a, b]), _) => format!(" | tables on, at least {a}% / {b}%"),
        _ => " | not active (firmware in charge)".to_string(),
    };
    let state = if f.applying { format!("{state} | applying a change") } else { state };
    let trial =
        f.trial_left_s.map(|s| format!(" | ON TRIAL: undone in {s} s unless kept")).unwrap_or_default();
    format!("fans: {what}{state}{trial}")
}

fn source_name(s: Source) -> &'static str {
    match s {
        Source::Hotter => "the hotter chip",
        Source::Cpu => "the CPU",
        Source::Gpu => "the GPU",
        Source::Separate => "separate CPU and GPU curves",
    }
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum How {
    /// The firmware decides
    Auto,
    /// Follow a curve
    Curve,
    /// Keep temperatures at or below targets (Gaming only)
    Target,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum SourceArg {
    Hotter,
    Cpu,
    Gpu,
    Separate,
}

impl From<SourceArg> for Source {
    fn from(s: SourceArg) -> Source {
        match s {
            SourceArg::Hotter => Source::Hotter,
            SourceArg::Cpu => Source::Cpu,
            SourceArg::Gpu => Source::Gpu,
            SourceArg::Separate => Source::Separate,
        }
    }
}

#[derive(clap::Args)]
pub struct FansArgs {
    /// quiet or gaming (Turbo is always full speed)
    mode: Mode,
    how: How,
    /// Curve points as TEMP:PERCENT, rising, e.g. 50:30,65:40,75:60,82:80. 30% minimum; at
    /// least 85% from 84 C and 100% from 88 C are always added
    #[arg(long)]
    curve: Option<String>,
    /// The temperature the curve follows
    #[arg(long, value_enum, default_value = "hotter")]
    source: SourceArg,
    /// With --source separate: the GPU's curve (--curve is then the CPU's)
    #[arg(long)]
    gpu_curve: Option<String>,
    /// Fans not linked: fan 1 uses --curve/--source, fan 2 the --fan2-* options
    #[arg(long)]
    separate: bool,
    /// With --separate: fan 2's curve points, as for --curve
    #[arg(long, requires = "separate")]
    fan2_curve: Option<String>,
    /// With --separate: the temperature fan 2 follows
    #[arg(long, value_enum, default_value = "gpu")]
    fan2_source: SourceArg,
    /// With --separate and --fan2-source separate: fan 2's GPU curve
    #[arg(long, requires = "separate")]
    fan2_gpu_curve: Option<String>,
    /// CPU target, 60-85 C
    #[arg(long, default_value_t = 80)]
    cpu: u8,
    /// GPU target, 60-85 C
    #[arg(long, default_value_t = 75)]
    gpu: u8,
    /// Apply without the 30-second trial
    #[arg(long)]
    no_trial: bool,
}

fn parse_curve(text: &str) -> Result<Curve> {
    let bad = || Error::Platform(format!("curve \"{text}\": write points as TEMP:PERCENT,TEMP:PERCENT"));
    let points = text
        .split(',')
        .map(|p| {
            let (t, s) = p.trim().split_once(':').ok_or_else(bad)?;
            Ok(Point(
                t.trim().parse().map_err(|_| bad())?,
                s.trim().trim_end_matches('%').parse().map_err(|_| bad())?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Curve(points))
}

fn parse_opt(text: &Option<String>) -> Result<Option<Curve>> {
    text.as_deref().map(parse_curve).transpose()
}

pub fn fans(a: FansArgs) -> Result<()> {
    let need = |c: &Option<String>, what: &str| {
        c.as_deref()
            .ok_or_else(|| Error::Platform(format!("{what} is needed for a curve")))
            .and_then(parse_curve)
    };
    let control = match a.how {
        How::Auto => FanControl::Auto,
        How::Target => FanControl::Target(Targets { cpu_c: a.cpu, gpu_c: a.gpu, linked: !a.separate }),
        How::Curve => FanControl::Curve(CurveSetup {
            linked: !a.separate,
            source: a.source.into(),
            curve: need(&a.curve, "--curve")?,
            gpu_curve: parse_opt(&a.gpu_curve)?,
            fan2: if a.separate {
                Some(FanRule {
                    source: a.fan2_source.into(),
                    curve: need(&a.fan2_curve, "--fan2-curve")?,
                    gpu_curve: parse_opt(&a.fan2_gpu_curve)?,
                })
            } else {
                None
            },
        }),
    };
    done(&Request::SetFans { mode: a.mode, control, trial: !a.no_trial })
}

pub fn keep() -> Result<()> {
    done(&Request::KeepFans)
}
