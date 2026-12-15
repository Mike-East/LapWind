//! The local pipe clients talk to: one JSON request per line, one reply line each. Requests are
//! passed to the control loop's thread, which owns the hardware.

use std::{
    io::{self, BufRead, BufReader, Read, Write},
    sync::mpsc::{self, Sender},
    thread,
    time::Duration,
};

use interprocess::local_socket::{GenericNamespaced, ListenerOptions, Stream, prelude::*};
use lapwind_core::protocol::{PIPE_NAME, Reply, Request, decode, encode};

pub type Job = (Request, Sender<Reply>);

/// The longest request accepted.
const MAX_LINE: u64 = 64 * 1024;

/// True if another Lapwind service is already answering on the pipe.
pub fn already_running() -> bool {
    PIPE_NAME.to_ns_name::<GenericNamespaced>().and_then(Stream::connect).is_ok()
}

/// Starts listening on a background thread.
pub fn serve(jobs: Sender<Job>) -> io::Result<()> {
    let name = PIPE_NAME.to_ns_name::<GenericNamespaced>()?;
    let listener = ListenerOptions::new().name(name).create_sync()?;
    thread::Builder::new().name("pipe".into()).spawn(move || {
        for conn in listener.incoming() {
            match conn {
                Ok(c) => {
                    let jobs = jobs.clone();
                    let _ = thread::Builder::new().name("client".into()).spawn(move || client(c, jobs));
                }
                Err(e) => log::warn!("pipe connection failed: {e}"),
            }
        }
    })?;
    Ok(())
}

fn client(conn: Stream, jobs: Sender<Job>) {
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
                Ok(request) => {
                    let (tx, rx) = mpsc::channel();
                    if jobs.send((request, tx)).is_err() {
                        return;
                    }
                    rx.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| Reply::Error {
                        message: "the service did not answer in time".into(),
                    })
                }
            }
        };
        if reader.get_mut().write_all(encode(&reply).as_bytes()).is_err() || too_long {
            return;
        }
    }
}
