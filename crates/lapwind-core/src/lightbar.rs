//! Light bar, controlled through the embedded controller.

use crate::{
    Result, Rgb,
    ec::{Control, Ec, EcWrite, Level, ReadReg},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
    pub off: bool,
    pub rainbow: bool,
    /// Raw channel levels, 0-36.
    pub levels: [u8; 3],
    pub control: u8,
}

pub fn state(ec: &Ec) -> Result<State> {
    let control = ec.read(ReadReg::LightbarControl)?;
    Ok(State {
        off: Control::is_off(control),
        rainbow: Control::is_rainbow(control),
        levels: [
            ec.read(ReadReg::LightbarRed)?,
            ec.read(ReadReg::LightbarGreen)?,
            ec.read(ReadReg::LightbarBlue)?,
        ],
        control,
    })
}

pub fn solid(ec: &Ec, c: Rgb) -> Result<()> {
    ec.write(EcWrite::LightbarRed(Level::from_channel(c.r)))?;
    ec.write(EcWrite::LightbarGreen(Level::from_channel(c.g)))?;
    ec.write(EcWrite::LightbarBlue(Level::from_channel(c.b)))?;
    let now = ec.read(ReadReg::LightbarControl)?;
    ec.write(EcWrite::LightbarControl(Control::solid(now)))
}

pub fn rainbow(ec: &Ec) -> Result<()> {
    let now = ec.read(ReadReg::LightbarControl)?;
    ec.write(EcWrite::LightbarControl(Control::rainbow(now)))
}

pub fn off(ec: &Ec) -> Result<()> {
    let now = ec.read(ReadReg::LightbarControl)?;
    ec.write(EcWrite::LightbarControl(Control::off(now)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ec::fake::FakeController;

    /// T-CORE-10: lighting code writing a fan, power or battery register.
    #[test]
    fn only_light_bar_registers_are_ever_written() {
        let f = FakeController::new(&[(0x748, 0x8D)]);
        let ec = f.ec().unwrap();
        solid(&ec, Rgb { r: 255, g: 1, b: 77 }).unwrap();
        rainbow(&ec).unwrap();
        off(&ec).unwrap();
        assert!(state(&ec).unwrap().off);
        assert!(f.writes().iter().all(|(a, _)| (0x748..=0x74B).contains(a)));
    }
}
