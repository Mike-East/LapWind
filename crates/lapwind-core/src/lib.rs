//! Lapwind's hardware access for Uniwill GK7NXXR laptops. The evidence behind each value is in
//! the project's hardware notes.

#[cfg(feature = "client")]
pub mod client;
pub mod control;
pub mod curve;
pub mod ec;
pub mod events;
pub mod fan;
pub mod keyboard;
pub mod lightbar;
pub mod monitor;
pub mod protocol;
pub mod safety;
pub mod settings;
pub mod target;

#[cfg(windows)]
mod ec_windows;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("this needs administrator rights")]
    NeedsAdmin,
    #[error("unexpected project ID 0x{0:02X} (expected 0x10, GK7NXXR); refusing to continue")]
    WrongModel(u8),
    #[error("the embedded controller reported a failure at register 0x{0:03X}")]
    EcFailure(u16),
    #[error("register 0x{reg:03X} reads 0x{got:02X} after writing 0x{wrote:02X}")]
    NotApplied { reg: u16, wrote: u8, got: u8 },
    #[error("value at 0x{0:03X} kept changing while it was being read")]
    Unstable(u16),
    #[error("keyboard controller (USB 048D:6004 rev 0.03) not found")]
    KeyboardNotFound,
    #[error("unexpected reply from the keyboard controller: {0:02X?}")]
    KeyboardReply([u8; 8]),
    #[error("{what} must be 0-{max}, got {got}")]
    OutOfRange { what: &'static str, max: u8, got: u8 },
    #[error("not supported on this system yet: {0}")]
    Unsupported(&'static str),
    #[error("{0}")]
    Platform(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// A colour with 8 bits per channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl std::str::FromStr for Rgb {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, String> {
        let named = match s.to_ascii_lowercase().as_str() {
            "red" => Some((255, 0, 0)),
            "green" => Some((0, 255, 0)),
            "blue" => Some((0, 0, 255)),
            "white" => Some((255, 255, 255)),
            "yellow" => Some((255, 119, 0)),
            "orange" => Some((255, 28, 0)),
            "teal" => Some((0, 255, 255)),
            "purple" => Some((255, 0, 255)),
            _ => None,
        };
        if let Some((r, g, b)) = named {
            return Ok(Rgb { r, g, b });
        }
        let hex = s.strip_prefix('#').unwrap_or(s);
        if hex.len() != 6 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("use RRGGBB, or a name such as red, green, blue or white".into());
        }
        let v = u32::from_str_radix(hex, 16).map_err(|e| e.to_string())?;
        Ok(Rgb { r: (v >> 16) as u8, g: (v >> 8) as u8, b: v as u8 })
    }
}

impl std::fmt::Display for Rgb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

/// Stored as text, `#RRGGBB` or a colour name.
impl serde::Serialize for Rgb {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for Rgb {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Rgb, D::Error> {
        let s = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}
