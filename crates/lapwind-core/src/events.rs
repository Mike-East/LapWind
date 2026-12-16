//! Events the firmware sends to software. The one Lapwind uses is the mode button: while the
//! controller's manual-control bit is set (needed for custom fan tables), the firmware no longer
//! changes the fan mode itself when the button is pressed, and only sends this event.

use crate::Result;

/// The mode button next to the power button (`UNIWILL_OSD_PERFORMANCE_MODE_TOGGLE` in Linux).
pub const MODE_BUTTON: u32 = 0xB0;

/// Calls `on_event` with each event code, on a thread of its own, for as long as the program runs.
/// Fails at once if events cannot be received.
pub fn listen(on_event: impl FnMut(u32) + Send + 'static) -> Result<()> {
    #[cfg(windows)]
    return windows::listen(on_event);
    #[cfg(not(windows))]
    {
        let _ = on_event;
        Err(crate::Error::Unsupported("firmware events"))
    }
}

#[cfg(windows)]
mod windows {
    use std::{sync::mpsc, thread};

    use serde::Deserialize;
    use wmi::WMIConnection;

    use crate::{Error, Result};

    #[derive(Deserialize)]
    #[allow(non_camel_case_types, non_snake_case)]
    struct AcpiTest_EventULong {
        ULong: u32,
    }

    pub(super) fn listen(mut on_event: impl FnMut(u32) + Send + 'static) -> Result<()> {
        // A WMI connection belongs to the thread that made it, so the subscription is made on
        // the listening thread, which reports whether it worked before listening.
        let (ready, started) = mpsc::channel();
        thread::Builder::new()
            .name("firmware events".into())
            .spawn(move || {
                let fail = |e: wmi::WMIError| {
                    let _ = ready.send(Err(Error::Platform(format!("WMI events: {e}"))));
                };
                let con = match WMIConnection::with_namespace_path("root\\wmi") {
                    Ok(c) => c,
                    Err(e) => return fail(e),
                };
                let events =
                    match con.raw_notification::<AcpiTest_EventULong>("SELECT * FROM AcpiTest_EventULong") {
                        Ok(e) => e,
                        Err(e) => return fail(e),
                    };
                let _ = ready.send(Ok(()));
                for event in events.flatten() {
                    on_event(event.ULong);
                }
            })
            .map_err(|e| Error::Platform(format!("could not start the event thread: {e}")))?;
        started.recv().unwrap_or_else(|_| Err(Error::Platform("the event thread stopped".into())))
    }
}
