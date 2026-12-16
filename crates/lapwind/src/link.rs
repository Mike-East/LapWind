//! The connection to the service, on a background thread: status every second, history every two
//! seconds, settings when they may have changed, and the user's commands in between. The window
//! only reads what this thread last received, so a slow service never freezes it.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, MutexGuard,
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use eframe::egui;
use lapwind_core::{
    client::{self, Failure},
    fan::Mode,
    protocol::{Reading, Reply, Request, Status},
    settings::Settings,
};

/// History kept, seconds.
const HOUR_S: u64 = 3600;
/// Status is answered at once from what the service last published, so asking often is cheap;
/// a mode changed by the laptop's button shows within this.
const STATUS_EVERY: Duration = Duration::from_millis(250);
const HISTORY_EVERY: Duration = Duration::from_secs(2);
/// Command results shown, newest last.
const MESSAGES_KEPT: usize = 5;
/// How long a choice is shown before the service has confirmed it.
const PENDING_FOR: Duration = Duration::from_secs(6);

#[derive(Default)]
pub struct Shared {
    pub status: Option<Status>,
    pub settings: Option<Settings>,
    /// Oldest first; the last hour.
    pub history: VecDeque<Reading>,
    /// Why the service cannot be reached, if it cannot.
    pub problem: Option<String>,
    pub messages: VecDeque<Message>,
    /// A mode or lighting just asked for, shown at once until the service confirms it (or for
    /// PENDING_FOR at most). The service answers within a sensor round, about 1.5 s.
    pending_mode: Option<(Mode, Instant)>,
}

pub struct Message {
    pub at: Instant,
    pub text: String,
    pub error: bool,
}

#[derive(Clone)]
pub struct Link {
    shared: Arc<Mutex<Shared>>,
    tx: mpsc::Sender<Request>,
    /// Commands sent but not yet shown; drained into `shared` by the next [`Link::get`]. A lock of
    /// its own, so [`Link::send`] works while a page holds the `shared` guard.
    unshown: Arc<Mutex<Vec<Request>>>,
}

impl Link {
    pub fn start(ctx: egui::Context) -> Link {
        let shared = Arc::new(Mutex::new(Shared {
            problem: Some("connecting to the service".into()),
            ..Shared::default()
        }));
        let (tx, rx) = mpsc::channel();
        let s = shared.clone();
        thread::Builder::new()
            .name("link".into())
            .spawn(move || run(&s, &rx, &ctx))
            .expect("could not start the service link thread");
        Link { shared, tx, unshown: Arc::default() }
    }

    /// Queues a command; its result arrives as a message. Mode, max-fans and lighting choices
    /// show from the next frame, before the service has answered. Does not take the `shared`
    /// lock, so a page may call it while it holds [`Link::get`].
    pub fn send(&self, request: Request) {
        self.unshown.lock().unwrap_or_else(|e| e.into_inner()).push(request.clone());
        let _ = self.tx.send(request);
    }

    pub fn get(&self) -> MutexGuard<'_, Shared> {
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        for request in self.unshown.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
            show_at_once(&mut s, &request);
        }
        s
    }
}

fn run(shared: &Mutex<Shared>, rx: &mpsc::Receiver<Request>, ctx: &egui::Context) {
    let lock = || shared.lock().unwrap_or_else(|e| e.into_inner());
    let mut next_status = Instant::now();
    let mut next_history = Instant::now();
    let mut need_settings = true;
    let mut newest: Option<u64> = None;
    loop {
        match rx.recv_timeout(next_status.saturating_duration_since(Instant::now())) {
            Ok(request) => {
                let message = match client::ask(&request) {
                    Ok(Reply::Done { message }) => {
                        Message { at: Instant::now(), text: message, error: false }
                    }
                    Ok(Reply::Error { message }) => {
                        Message { at: Instant::now(), text: message, error: true }
                    }
                    Ok(_) => Message { at: Instant::now(), text: "done".into(), error: false },
                    Err(f) => Message { at: Instant::now(), text: f.to_string(), error: true },
                };
                // A preview follows every edit on the Lighting page: only a failure is worth a notice.
                let quiet = matches!(request, Request::PreviewLighting { .. }) && !message.error;
                if !quiet {
                    let mut s = lock();
                    s.messages.push_back(message);
                    while s.messages.len() > MESSAGES_KEPT {
                        s.messages.pop_front();
                    }
                }
                // Show the effect at once.
                need_settings = true;
                next_status = Instant::now();
                ctx.request_repaint();
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        next_status = Instant::now() + STATUS_EVERY;

        match client::ask(&Request::Status) {
            Ok(Reply::Status(mut status)) => {
                let mut s = lock();
                if let Some((mode, at)) = s.pending_mode {
                    if status.mode == mode || at.elapsed() > PENDING_FOR {
                        s.pending_mode = None;
                    } else {
                        // Asked for before the service had the change.
                        status.mode = mode;
                    }
                }
                s.status = Some(*status);
                s.problem = None;
            }
            other => {
                let problem = match other {
                    Err(Failure::NotRunning) => {
                        "the Lapwind service is not running (start it with: lapwind-service --console, as administrator)"
                            .to_string()
                    }
                    Err(f) => f.to_string(),
                    Ok(Reply::Error { message }) => format!("the service says: {message}"),
                    Ok(_) => "unexpected reply from the service".into(),
                };
                let mut s = lock();
                s.status = None;
                s.problem = Some(problem);
                drop(s);
                // Everything is fetched again once it is back.
                need_settings = true;
                newest = None;
                ctx.request_repaint();
                continue;
            }
        }

        if need_settings && let Ok(Reply::Settings(settings)) = client::ask(&Request::Settings) {
            lock().settings = Some(*settings);
            need_settings = false;
        }

        if Instant::now() >= next_history {
            next_history = Instant::now() + HISTORY_EVERY;
            if let Ok(Reply::History { samples }) = client::ask(&Request::History { since: newest }) {
                let mut s = lock();
                if newest.is_none() {
                    s.history.clear();
                }
                s.history.extend(samples);
                if let Some(last) = s.history.back().map(|r| r.time) {
                    newest = Some(last);
                    while s.history.front().is_some_and(|r| r.time + HOUR_S < last) {
                        s.history.pop_front();
                    }
                }
            }
        }
        ctx.request_repaint();
    }
}

/// Shows a mode or lighting choice before the service has confirmed it.
fn show_at_once(s: &mut Shared, request: &Request) {
    match request {
        Request::SetMode { mode } => {
            s.pending_mode = Some((*mode, Instant::now()));
            if let Some(st) = &mut s.status {
                st.mode = *mode;
            }
        }
        Request::SetLighting { mode, lighting } => {
            if let Some(set) = &mut s.settings {
                match mode {
                    None => set.lighting.all = Some(lighting.clone()),
                    Some(m) => set.lighting.set(*m, lighting.clone()),
                }
            }
        }
        Request::SetLightingPerMode { on } => {
            if let Some(set) = &mut s.settings {
                set.lighting.set_per_mode(*on);
            }
        }
        _ => {}
    }
}
