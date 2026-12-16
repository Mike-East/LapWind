//! Lapwind's service: the only program that touches the fans. Milestone 2 runs it in a console
//! (`--console`); running as a Windows service comes with milestone 5.

mod controller;
mod demo;
mod fans;
mod logger;
mod pipe;
#[cfg(windows)]
mod vendor;

use std::{
    path::PathBuf,
    process::ExitCode,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

use clap::Parser;
use lapwind_core::{Error, ec::Ec, protocol::Request};

use crate::{
    controller::{Board, Controller},
    fans::TableUpdate,
};

/// Lapwind service: fan modes, safety rules, lighting.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Run in this console window until Ctrl+C (the only way to run it in this version)
    #[arg(long)]
    console: bool,
    /// Settings file [default: %ProgramData%\Lapwind\settings.toml]
    #[arg(long)]
    settings: Option<PathBuf>,
    /// Log file [default: %ProgramData%\Lapwind\lapwind.log]
    #[arg(long)]
    log: Option<PathBuf>,
    /// Stop cleanly after this many minutes, as after Ctrl+C (for unattended checks)
    #[arg(long, value_name = "MINUTES", value_parser = clap::value_parser!(u64).range(1..=1440))]
    run_for: Option<u64>,
    /// How a loaded fan table is changed: in place with custom curves on, or by loading it
    /// again (for hardware test 5)
    #[arg(long, value_enum, default_value_t = TableUpdate::InPlace)]
    table_update: TableUpdate,
    /// Run on a pretend laptop: no hardware is touched, no administrator rights are needed and
    /// the vendor software is left alone. Settings and log go to a temporary folder unless given.
    /// For trying the app
    #[arg(long)]
    demo: bool,
}

const TICK: Duration = Duration::from_secs(1);
/// A waiting command may cut a sensor round short only while the last complete round is this
/// recent, so a stream of commands cannot hold off the readings and the safety rules.
const ROUND_AT_LEAST_EVERY: Duration = Duration::from_secs(3);

fn data_dir() -> PathBuf {
    let base = std::env::var_os("ProgramData").unwrap_or_else(|| "C:\\ProgramData".into());
    PathBuf::from(base).join("Lapwind")
}

fn main() -> ExitCode {
    let args = Args::parse();
    if !args.console {
        eprintln!("Running as a Windows service comes in a later version. Use: lapwind-service --console");
        return ExitCode::FAILURE;
    }
    let dir = if args.demo { std::env::temp_dir().join("lapwind-demo") } else { data_dir() };
    logger::init(&args.log.unwrap_or_else(|| dir.join("lapwind.log")));
    log::info!(
        "Lapwind service {} starting (console mode{})",
        env!("CARGO_PKG_VERSION"),
        if args.demo { ", demo: no hardware is touched" } else { "" }
    );
    let settings = args.settings.unwrap_or_else(|| dir.join("settings.toml"));
    let deadline = args.run_for.map(|m| Instant::now() + Duration::from_secs(m * 60));
    match run(settings, deadline, args.table_update, args.demo) {
        Ok(()) => {
            log::info!("stopped");
            ExitCode::SUCCESS
        }
        Err(e) => {
            log::error!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run(
    settings: PathBuf,
    deadline: Option<Instant>,
    table_update: TableUpdate,
    demo: bool,
) -> Result<(), String> {
    if pipe::already_running() {
        return Err("another Lapwind service is already running".into());
    }
    // Checked before the vendor software is stopped, so a refusal changes nothing.
    let (pretend, ec) = if demo {
        let (d, ec) = demo::Demo::start()?;
        (Some(d), ec)
    } else {
        let ec = Ec::open().map_err(|e| match e {
            Error::NeedsAdmin => {
                "this needs administrator rights: open the terminal with \"Run as administrator\"".into()
            }
            other => other.to_string(),
        })?;
        (None, ec)
    };

    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    ctrlc::set_handler(move || flag.store(true, Ordering::SeqCst))
        .map_err(|e| format!("Ctrl+C handler: {e}"))?;

    // Declared first, so it is dropped last: the vendor software starts again only after the
    // controller has handed the fans back. A demo leaves it alone.
    #[cfg(windows)]
    let _vendor = if demo { None } else { Some(vendor::Vendor::stop()?) };

    let (jobs, requests) = mpsc::channel();
    let board = Arc::new(Mutex::new(Board::default()));
    let waiting = Arc::new(AtomicUsize::new(0));
    if !demo {
        listen_for_the_mode_button(jobs.clone(), waiting.clone());
    }
    pipe::serve(jobs, board.clone(), waiting.clone()).map_err(|e| format!("could not open the pipe: {e}"))?;

    let mut ctl = Controller::start(ec, settings, table_update, !demo);
    ctl.interrupt_with(waiting.clone());
    ctl.publish(&board);
    log::info!("running. Stop with Ctrl+C (closing the window skips the clean hand-back)");
    let mut next = Instant::now();
    let mut last_round = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        if deadline.is_some_and(|d| Instant::now() >= d) {
            log::info!("run time over");
            break;
        }
        // Commands first: each is answered as soon as the loop is free, and what a command leaves
        // for after its reply is done once no other command is waiting.
        let mut answered = false;
        while let Ok((request, reply)) = requests.try_recv() {
            waiting.fetch_sub(1, Ordering::SeqCst);
            let _ = reply.send(ctl.handle(request));
            ctl.publish(&board);
            answered = true;
        }
        if answered {
            ctl.finish();
            ctl.publish(&board);
            continue;
        }
        let now = Instant::now();
        if now >= next {
            // A sensor round takes about 1.4 s (9 reads at 0.15 s). A command arriving meanwhile
            // stops it between two reads, unless the readings are getting old.
            let may_stop = last_round.elapsed() < ROUND_AT_LEAST_EVERY;
            let stop_for_command = || may_stop && waiting.load(Ordering::SeqCst) > 0;
            if ctl.tick_unless(&stop_for_command) {
                if let Some(d) = &pretend {
                    d.tick();
                }
                last_round = Instant::now();
                next = (next + TICK).max(now);
            }
            ctl.publish(&board);
            continue;
        }
        match requests.recv_timeout(next - now) {
            Ok((request, reply)) => {
                waiting.fetch_sub(1, Ordering::SeqCst);
                let _ = reply.send(ctl.handle(request));
                ctl.publish(&board);
                // Anything else waiting is answered at the top before this one is finished.
                if requests_waiting(&waiting) {
                    continue;
                }
                ctl.finish();
                ctl.publish(&board);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                // The pipe thread has gone: nothing more will arrive, but the fans still need
                // the loop.
                std::thread::sleep(next.saturating_duration_since(Instant::now()));
            }
        }
    }
    log::info!("stopping");
    Ok(())
}

/// Passes presses of the laptop's mode button to the control loop as commands. Without it the
/// button does nothing while custom fan tables are on.
fn listen_for_the_mode_button(jobs: mpsc::Sender<pipe::Job>, waiting: Arc<AtomicUsize>) {
    let started = lapwind_core::events::listen(move |code| {
        if code != lapwind_core::events::MODE_BUTTON {
            log::debug!("firmware event 0x{code:02X}");
            return;
        }
        log::info!("mode button pressed (firmware event 0xB0)");
        // Give the firmware a moment, for when it steps the fan mode itself.
        std::thread::sleep(Duration::from_millis(100));
        let (reply, _) = mpsc::channel();
        waiting.fetch_add(1, Ordering::SeqCst);
        if jobs.send((Request::ModeButton, reply)).is_err() {
            waiting.fetch_sub(1, Ordering::SeqCst);
        }
    });
    match started {
        Ok(()) => log::info!("listening for the mode button"),
        Err(e) => log::warn!("the mode button will only work while custom fan control is off: {e}"),
    }
}

fn requests_waiting(waiting: &AtomicUsize) -> bool {
    waiting.load(Ordering::SeqCst) > 0
}
