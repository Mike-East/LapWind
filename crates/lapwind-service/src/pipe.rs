//! The local pipe clients talk to: one JSON request per line, one reply line each. Requests are
//! passed to the control loop's thread, which owns the hardware.

use std::{
    io::{self, BufRead, BufReader, Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Sender},
    },
    thread,
    time::Duration,
};

use interprocess::local_socket::{GenericNamespaced, ListenerOptions, Stream, prelude::*};
use lapwind_core::protocol::{Reply, Request, decode, encode, pipe_name};

use crate::controller::Board;

pub type Job = (Request, Sender<Reply>);

/// The longest request accepted.
const MAX_LINE: u64 = 64 * 1024;

/// True if another Lapwind service is already answering on the pipe.
pub fn already_running() -> bool {
    pipe_name().to_ns_name::<GenericNamespaced>().and_then(Stream::connect).is_ok()
}

/// Who may connect (Windows security descriptor string): SYSTEM and administrators fully, and the
/// user signed in at this computer (interactive logon) to read and write, so the app runs without
/// administrator rights. Every request is still checked against the safety limits, so a client
/// can do no more than the app's own controls allow. Remote clients are always refused, and the
/// pipe is created as the first instance, so starting fails if another program holds the name.
#[cfg(windows)]
const ACCESS: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)";

#[cfg(windows)]
fn options(name: interprocess::local_socket::Name<'_>) -> io::Result<ListenerOptions<'_>> {
    use interprocess::os::windows::{
        local_socket::ListenerOptionsExt, security_descriptor::SecurityDescriptor,
    };
    let sd = SecurityDescriptor::deserialize(&widestring::U16CString::from_str_truncate(ACCESS))?;
    Ok(ListenerOptions::new().name(name).security_descriptor(sd))
}

#[cfg(not(windows))]
fn options(name: interprocess::local_socket::Name<'_>) -> io::Result<ListenerOptions<'_>> {
    Ok(ListenerOptions::new().name(name))
}

/// Starts listening on a background thread. Status, settings and history are answered from
/// `board` at once; commands go to the control loop, and `waiting` counts those not yet taken,
/// so the loop can cut a sensor round short for them.
pub fn serve(jobs: Sender<Job>, board: Arc<Mutex<Board>>, waiting: Arc<AtomicUsize>) -> io::Result<()> {
    let name = pipe_name().to_ns_name::<GenericNamespaced>()?;
    let listener = options(name)?.create_sync()?;
    thread::Builder::new().name("pipe".into()).spawn(move || {
        for conn in listener.incoming() {
            match conn {
                Ok(c) => {
                    let (jobs, board, waiting) = (jobs.clone(), board.clone(), waiting.clone());
                    let _ = thread::Builder::new()
                        .name("client".into())
                        .spawn(move || client(c, &jobs, &board, &waiting));
                }
                Err(e) => log::warn!("pipe connection failed: {e}"),
            }
        }
    })?;
    Ok(())
}

fn client(conn: Stream, jobs: &Sender<Job>, board: &Mutex<Board>, waiting: &AtomicUsize) {
    let mut reader = BufReader::new(conn);
    loop {
        let mut line = String::new();
        match (&mut reader).take(MAX_LINE).read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let too_long = !line.ends_with('\n');
        let reply = if too_long {
            Reply::Error { message: "request too long".into() }
        } else {
            match decode::<Request>(&line) {
                Err(message) => Reply::Error { message },
                Ok(request) => match published(board, &request) {
                    Some(reply) => reply,
                    None => {
                        let (tx, rx) = mpsc::channel();
                        waiting.fetch_add(1, Ordering::SeqCst);
                        if jobs.send((request, tx)).is_err() {
                            return;
                        }
                        rx.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| Reply::Error {
                            message: "the service did not answer in time".into(),
                        })
                    }
                },
            }
        };
        if reader.get_mut().write_all(encode(&reply).as_bytes()).is_err() || too_long {
            return;
        }
    }
}

/// The answer to a read-only request, from what the loop last published; `None` for commands,
/// and before the loop has published anything.
fn published(board: &Mutex<Board>, request: &Request) -> Option<Reply> {
    let b = board.lock().unwrap_or_else(|e| e.into_inner());
    match request {
        Request::Status => b.status.clone().map(|s| Reply::Status(Box::new(s))),
        Request::Settings => b.settings.clone().map(|s| Reply::Settings(Box::new(s))),
        Request::History { since } => b.status.as_ref().map(|_| Reply::History {
            samples: b.history.iter().filter(|r| since.is_none_or(|s| r.time > s)).copied().collect(),
        }),
        _ => None,
    }
}
