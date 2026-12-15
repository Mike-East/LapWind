//! Lapwind's service: the only program that touches the fans. Milestone 2 runs it in a console
//! (`--console`); running as a Windows service comes with milestone 5.

mod controller;
mod fans;
mod logger;
mod pipe;
#[cfg(windows)]
mod vendor;

use std::{
    path::PathBuf,
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

use clap::Parser;
use lapwind_core::{Error, ec::Ec};

use crate::{controller::Controller, fans::TableUpdate};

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
}

const TICK: Duration = Duration::from_secs(1);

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
    logger::init(&args.log.unwrap_or_else(|| data_dir().join("lapwind.log")));
    log::info!("Lapwind service {} starting (console mode)", env!("CARGO_PKG_VERSION"));
    let settings = args.settings.unwrap_or_else(|| data_dir().join("settings.toml"));
    let deadline = args.run_for.map(|m| Instant::now() + Duration::from_secs(m * 60));
    match run(settings, deadline, args.table_update) {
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

fn run(settings: PathBuf, deadline: Option<Instant>, table_update: TableUpdate) -> Result<(), String> {
    if pipe::already_running() {
        return Err("another Lapwind service is already running".into());
    }
    // Checked before the vendor software is stopped, so a refusal changes nothing.
    let ec = Ec::open().map_err(|e| match e {
        Error::NeedsAdmin => {
            "this needs administrator rights: open the terminal with \"Run as administrator\"".into()
        }
        other => other.to_string(),
    })?;

    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    ctrlc::set_handler(move || flag.store(true, Ordering::SeqCst))
        .map_err(|e| format!("Ctrl+C handler: {e}"))?;

    // Declared first, so it is dropped last: the vendor software starts again only after the
    // controller has handed the fans back.
    #[cfg(windows)]
    let _vendor = vendor::Vendor::stop()?;

    let (jobs, requests) = mpsc::channel();
    pipe::serve(jobs).map_err(|e| format!("could not open the pipe: {e}"))?;

    let mut ctl = Controller::start(ec, settings, table_update);
    log::info!("running. Stop with Ctrl+C (closing the window skips the clean hand-back)");
    let mut next = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        let now = Instant::now();
        if deadline.is_some_and(|d| now >= d) {
            log::info!("run time over");
            break;
        }
        if now >= next {
            ctl.tick();
            next += TICK;
            if next < now {
                next = now + TICK;
            }
        }
        let wait = next.saturating_duration_since(Instant::now()).min(Duration::from_millis(200));
        match requests.recv_timeout(wait) {
            Ok((request, reply)) => {
                let _ = reply.send(ctl.handle(request));
            }
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {}
        }
    }
    log::info!("stopping");
    Ok(())
}
