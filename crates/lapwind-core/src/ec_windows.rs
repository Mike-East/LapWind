//! EC transport through Windows' built-in WMI-ACPI driver.

use std::{thread, time::Duration};

use serde::Deserialize;
use wmi::{IWbemClassWrapper, Variant, WMIConnection, WMIError};

use crate::{Error, Result, ec::RawPort};

const CLASS: &str = "AcpiTest_MULong";
const METHOD: &str = "GetSetULong";
const FAILURE: u32 = 0xFEFE_FEFE;
const MAX_ADDR: u16 = 0xFFF;
const OP_READ: u64 = 0x0100 << 32;
/// The vendor's software waits about 6 ms between requests.
const GAP: Duration = Duration::from_millis(8);

// Reads and writes are built separately: a request without OP_READ is a write.
fn encode_read(addr: u16) -> u64 {
    OP_READ | u64::from(addr)
}
fn encode_write(addr: u16, value: u8) -> u64 {
    (u64::from(value) << 16) | u64::from(addr)
}

pub(crate) struct WmiPort {
    con: WMIConnection,
    signature: IWbemClassWrapper,
    path: String,
}

#[derive(Deserialize)]
#[allow(non_camel_case_types, non_snake_case)]
struct AcpiTest_MULong {
    __Path: String,
    InstanceName: String,
}

fn wmi_error(e: WMIError) -> Error {
    const ACCESS_DENIED: [i32; 2] = [0x8004_1003_u32 as i32, 0x8007_0005_u32 as i32];
    match e {
        WMIError::HResultError { hres } if ACCESS_DENIED.contains(&hres) => Error::NeedsAdmin,
        other => Error::Platform(format!("WMI: {other}")),
    }
}

impl WmiPort {
    pub(crate) fn open() -> Result<WmiPort> {
        let con = WMIConnection::with_namespace_path("root\\wmi").map_err(wmi_error)?;
        let instances: Vec<AcpiTest_MULong> = con.query().map_err(wmi_error)?;
        let path = instances
            .into_iter()
            .find(|i| i.InstanceName.eq_ignore_ascii_case("ACPI\\PNP0C14\\1_0"))
            .map(|i| i.__Path)
            .ok_or_else(|| Error::Platform("the laptop's WMI control interface was not found".into()))?;
        let signature = con
            .get_object(CLASS)
            .and_then(|c| c.get_method(METHOD))
            .map_err(wmi_error)?
            .ok_or_else(|| Error::Platform(format!("{METHOD} has no parameters")))?;
        Ok(WmiPort { con, signature, path })
    }

    fn call(&self, addr: u16, request: u64) -> Result<u32> {
        if addr > MAX_ADDR {
            return Err(Error::EcFailure(addr));
        }
        let params = self.signature.spawn_instance().map_err(wmi_error)?;
        // WMI takes 64-bit integers as decimal text.
        params.put_property("Data", request.to_string()).map_err(wmi_error)?;
        let out = self.con.exec_method(&self.path, METHOD, Some(&params)).map_err(wmi_error)?;
        thread::sleep(GAP);
        let value = out.ok_or(Error::EcFailure(addr))?.get_property("Return").map_err(wmi_error)?;
        match value {
            Variant::UI4(FAILURE) => Err(Error::EcFailure(addr)),
            Variant::UI4(v) => Ok(v),
            other => Err(Error::Platform(format!("unexpected WMI reply: {other:?}"))),
        }
    }
}

impl RawPort for WmiPort {
    fn read(&self, addr: u16) -> Result<u8> {
        Ok(self.call(addr, encode_read(addr))? as u8)
    }
    fn write(&self, addr: u16, value: u8) -> Result<()> {
        self.call(addr, encode_write(addr, value)).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T-CORE-01: a wrong request encoding would send a value to the wrong controller register.
    #[test]
    fn requests_match_the_tested_scripts() {
        assert_eq!(encode_read(0x740), 0x0000_0100_0000_0740);
        assert_eq!(encode_write(0x748, 0x8D), 0x0000_0000_008D_0748);
    }
}
