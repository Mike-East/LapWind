use std::{process::ExitCode, thread, time::Duration, time::Instant};

mod client;

use clap::{Parser, Subcommand, ValueEnum};
use lapwind_core::{
    Error, Result, Rgb,
    ec::Ec,
    fan::Mode,
    keyboard::{Brightness, Direction, Effect, Keyboard, PaletteColour, Speed},
    lightbar,
    monitor::Snapshot,
};

/// Lapwind command-line tool for Uniwill GK7NXXR laptops.
///
/// `status`, `mode`, `lighting`, `fans`, `keep` and `history` talk to the Lapwind service. `reset` does too, and
/// works directly when the service is not running. The other commands use the hardware
/// directly, for testing.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// What the service is doing: mode, temperatures, fans, warnings
    Status {
        /// As one line of JSON, for scripts
        #[arg(long)]
        json: bool,
    },
    /// Choose the fan mode: quiet, gaming or turbo (both fans at 100%)
    Mode { mode: Mode },
    /// Firmware automatic in Quiet; works without the service too (needs administrator rights)
    Reset,
    /// Readings the service kept (one every 2 s, up to an hour)
    History {
        /// Only the last this many minutes
        #[arg(long, default_value_t = 5)]
        minutes: u64,
    },
    /// The lighting for every mode, or (with --mode) one mode's own; --per-mode on/off chooses which is used
    Lighting(client::LightingArgs),
    /// What the fans do in Quiet or Gaming: firmware automatic, a curve, or target temperatures.
    /// A change to the active mode is undone after 30 s unless kept with `keep`
    Fans(client::FansArgs),
    /// Keep the fan setting on trial
    Keep,
    /// Keyboard lighting (no administrator rights needed)
    #[command(subcommand)]
    Kbd(Kbd),
    /// Light bar (needs administrator rights)
    #[command(subcommand)]
    Lightbar(Bar),
    /// Temperatures, fan speeds and fan mode (needs administrator rights)
    Monitor {
        /// Repeat every this many seconds until stopped with Ctrl+C
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..=3600))]
        watch: Option<u64>,
        /// Stop after this many readings
        #[arg(long, requires = "watch")]
        count: Option<u64>,
        /// Also show how long each reading took
        #[arg(long)]
        timing: bool,
    },
}

#[derive(Subcommand)]
enum Kbd {
    /// Show the current effect
    State,
    /// Set every key to one colour: RRGGBB, or a name such as red or white
    #[command(alias = "color")]
    Colour {
        colour: Rgb,
        /// 0-50
        #[arg(long, default_value_t = 25)]
        brightness: u8,
    },
    /// Change brightness only, 0-50
    Brightness { level: u8 },
    /// Run one of the built-in effects
    Effect {
        effect: EffectArg,
        /// 0-50
        #[arg(long, default_value_t = 25)]
        brightness: u8,
        /// Raw controller value, 0-10
        #[arg(long, default_value_t = 5)]
        speed: u8,
        /// Ignored by wave, rainbow and marquee
        #[arg(long, alias = "color", value_enum, default_value = "random")]
        colour: ColourArg,
        /// Used by wave only
        #[arg(long, value_enum, default_value = "right")]
        direction: DirectionArg,
    },
    /// Turn the keyboard lighting off
    Off,
}

#[derive(Subcommand)]
enum Bar {
    /// Show the current setting
    State,
    /// Set one colour: RRGGBB, or a name such as red or white
    #[command(alias = "color")]
    Colour { colour: Rgb },
    /// Cycle through colours
    Rainbow,
    /// Turn the light bar off
    Off,
}

macro_rules! arg_enum {
    ($arg:ident => $target:ident { $($v:ident),+ $(,)? }) => {
        #[derive(Clone, Copy, ValueEnum)]
        enum $arg { $($v),+ }
        impl From<$arg> for $target {
            fn from(a: $arg) -> $target { match a { $($arg::$v => $target::$v),+ } }
        }
    };
}
arg_enum!(EffectArg => Effect { Static, Breathing, Wave, Reactive, Rainbow, Ripple, Marquee, Raindrop, Aurora, Fireworks });
arg_enum!(ColourArg => PaletteColour { Red, Orange, Yellow, Green, Blue, Teal, Purple, Random });
arg_enum!(DirectionArg => Direction { Right, Left, Up, Down });

fn keyboard(cmd: Kbd) -> Result<()> {
    let k = Keyboard::open()?;
    match cmd {
        Kbd::State => {}
        Kbd::Colour { colour, brightness } => k.solid(colour, Brightness::new(brightness)?)?,
        Kbd::Brightness { level } => k.set_brightness(Brightness::new(level)?)?,
        Kbd::Effect { effect, brightness, speed, colour, direction } => k.effect(
            effect.into(),
            Speed::new(speed)?,
            Brightness::new(brightness)?,
            colour.into(),
            direction.into(),
        )?,
        Kbd::Off => k.off()?,
    }
    thread::sleep(Duration::from_millis(100));
    let s = k.state()?;
    println!(
        "keyboard: {}, effect 0x{:02X}, brightness {}/50, speed {}  [{}]",
        if s.on { "on" } else { "off" },
        s.effect,
        s.brightness,
        s.speed,
        s.raw.map(|b| format!("{b:02X}")).join(" ")
    );
    Ok(())
}

fn light_bar(cmd: Bar) -> Result<()> {
    let ec = Ec::open()?;
    match cmd {
        Bar::State => {}
        Bar::Colour { colour } => lightbar::solid(&ec, colour)?,
        Bar::Rainbow => lightbar::rainbow(&ec)?,
        Bar::Off => lightbar::off(&ec)?,
    }
    let s = lightbar::state(&ec)?;
    let mode = match (s.off, s.rainbow) {
        (true, _) => "off",
        (_, true) => "rainbow",
        _ => "colour",
    };
    let [r, g, b] = s.levels;
    println!("light bar: {mode}, red {r}/36, green {g}/36, blue {b}/36  [control 0x{:02X}]", s.control);
    Ok(())
}

fn monitor(watch: Option<u64>, count: Option<u64>, timing: bool) -> Result<()> {
    let ec = Ec::open()?;
    let mut done = 0;
    loop {
        let start = Instant::now();
        let s = Snapshot::read(&ec)?;
        let [f1, f2] = s.fans;
        print!(
            "CPU {} C | GPU {} C | fan 1 {} rpm ({}%) | fan 2 {} rpm ({}%) | mode {} [0x{:02X}]",
            s.cpu_c,
            s.gpu_c,
            f1.rpm,
            f1.duty_percent,
            f2.rpm,
            f2.duty_percent,
            s.mode(),
            s.mode_raw
        );
        if timing {
            print!(" | {} ms", start.elapsed().as_millis());
        }
        println!();
        done += 1;
        match watch {
            Some(seconds) if count.is_none_or(|c| done < c) => thread::sleep(Duration::from_secs(seconds)),
            _ => return Ok(()),
        }
    }
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Status { json } => client::status(json),
        Command::Mode { mode } => client::mode(mode),
        Command::Reset => client::reset(),
        Command::History { minutes } => client::history(minutes),
        Command::Lighting(a) => client::lighting(a),
        Command::Fans(a) => client::fans(a),
        Command::Keep => client::keep(),
        Command::Kbd(c) => keyboard(c),
        Command::Lightbar(c) => light_bar(c),
        Command::Monitor { watch, count, timing } => monitor(watch, count, timing),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            if matches!(e, Error::NeedsAdmin) {
                eprintln!("Open a terminal with \"Run as administrator\" and try again.");
            }
            ExitCode::FAILURE
        }
    }
}
