//! The client side of the service's pipe, for the app and the command-line tool: one request,
//! one reply, on a fresh connection each time.

use std::io::{self, BufRead, BufReader, Read, Write};

use interprocess::local_socket::{GenericNamespaced, Stream, prelude::*};

use crate::protocol::{Reply, Request, decode, encode, pipe_name};

/// The longest reply read (a full hour of history is about 300 KB).
const MAX_REPLY: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Nothing is listening: the service is not running.
    NotRunning,
    /// The pipe exists but this user may not use it.
    Refused,
    Other(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::NotRunning => write!(f, "the Lapwind service is not running"),
            Failure::Refused => write!(f, "the Lapwind service refused the connection"),
            Failure::Other(m) => write!(f, "{m}"),
        }
    }
}

/// Sends one request and waits for its reply. A reply of [`Reply::Error`] is returned as it is.
pub fn ask(request: &Request) -> Result<Reply, Failure> {
    let name = pipe_name().to_ns_name::<GenericNamespaced>().map_err(|e| Failure::Other(e.to_string()))?;
    let stream = Stream::connect(name).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => Failure::NotRunning,
        io::ErrorKind::PermissionDenied => Failure::Refused,
        _ => Failure::Other(format!("could not reach the service: {e}")),
    })?;
    let mut reader = BufReader::new(stream);
    let talk = |r: &mut BufReader<Stream>| -> io::Result<String> {
        r.get_mut().write_all(encode(request).as_bytes())?;
        let mut line = String::new();
        r.take(MAX_REPLY).read_line(&mut line)?;
        Ok(line)
    };
    let line =
        talk(&mut reader).map_err(|e| Failure::Other(format!("lost the connection to the service: {e}")))?;
    decode(&line).map_err(Failure::Other)
}
