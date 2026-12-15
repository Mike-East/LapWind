//! The vendor's fan software (TFG Gaming Center U). It writes the same controller registers, so
//! it must not run alongside Lapwind. It is stopped at start and started again at exit.

use std::{ffi::OsStr, path::PathBuf, process::Command, thread, time::Duration};

use serde::Deserialize;
use windows_service::{
    service::{ServiceAccess, ServiceState},
    service_manager::{ServiceManager, ServiceManagerAccess},
};

const SERVICE: &str = "GCUBridge";
const PROCESS: &str = "GCUService.exe";

fn vendor_dir() -> PathBuf {
    let base = std::env::var_os("ProgramFiles").unwrap_or_else(|| "C:\\Program Files".into());
    PathBuf::from(base).join("OEM\\TFG Gaming Center U\\UniwillService")
}

#[derive(Deserialize)]
#[serde(rename = "Win32_Process")]
#[allow(non_snake_case)]
struct Win32Process {
    ProcessId: u32,
    ExecutablePath: Option<String>,
}

/// Processes started from the vendor's folder.
fn vendor_processes() -> Result<Vec<u32>, String> {
    let con = wmi::WMIConnection::new().map_err(|e| format!("WMI: {e}"))?;
    let all: Vec<Win32Process> = con
        .raw_query("SELECT ProcessId, ExecutablePath FROM Win32_Process")
        .map_err(|e| format!("WMI: {e}"))?;
    let dir = vendor_dir().to_string_lossy().to_lowercase();
    Ok(all
        .into_iter()
        .filter(|p| p.ExecutablePath.as_ref().is_some_and(|x| x.to_lowercase().starts_with(&dir)))
        .map(|p| p.ProcessId)
        .collect())
}

/// Started again when dropped, if it was running before.
pub struct Vendor {
    restart: bool,
}

impl Vendor {
    /// Stops the vendor software and checks that none of it is left running. If that fails
    /// part-way, whatever was stopped is started again.
    pub fn stop() -> Result<Vendor, String> {
        let mut v = Vendor { restart: false };
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
            .map_err(|e| format!("service manager: {e}"))?;
        match manager.open_service(SERVICE, ServiceAccess::QUERY_STATUS | ServiceAccess::STOP) {
            Ok(svc) => {
                let state = svc.query_status().map_err(|e| format!("{SERVICE}: {e}"))?.current_state;
                if state != ServiceState::Stopped {
                    log::info!("stopping the vendor software ({SERVICE})");
                    v.restart = true;
                    svc.stop().map_err(|e| format!("could not stop {SERVICE}: {e}"))?;
                    for _ in 0..30 {
                        if svc.query_status().is_ok_and(|s| s.current_state == ServiceState::Stopped) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(500));
                    }
                }
            }
            Err(_) => log::info!("vendor service {SERVICE} not found"),
        }
        for pid in vendor_processes()? {
            v.restart = true;
            log::info!("ending vendor process {pid}");
            let _ = Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).output();
        }
        thread::sleep(Duration::from_secs(1));
        let left = vendor_processes()?;
        if !left.is_empty() {
            return Err(format!(
                "vendor software still running (process {left:?}); both would control the fans"
            ));
        }
        Ok(v)
    }
}

impl Drop for Vendor {
    fn drop(&mut self) {
        if !self.restart {
            return;
        }
        let started = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
            .and_then(|m| m.open_service(SERVICE, ServiceAccess::START))
            .and_then(|s| s.start::<&OsStr>(&[]));
        match started {
            Ok(()) => log::info!("vendor software started again ({SERVICE}; it starts {PROCESS} itself)"),
            Err(e) => log::error!(
                "could not start the vendor software again: {e}. Start the {SERVICE} service in Services, or restart Windows"
            ),
        }
    }
}
