//! What the fans do in Quiet and Gaming: firmware automatic, a curve, or target temperatures.
//!
//! The firmware runs each fan's table from one chip: fan 1 from the CPU, fan 2 from the GPU
//! (hardware test 4). Anything else (both fans following the hotter chip, a fan following the
//! other chip, two curves) is done by the service raising a fan's table to the speed wanted. A
//! fan whose curve follows its own chip needs no help, so it keeps running correctly by itself
//! if the service stops.

use serde::{Deserialize, Serialize};

use crate::{
    curve::{Curve, Point},
    fan::Mode,
    target::Targets,
};

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "control", rename_all = "lowercase")]
pub enum FanControl {
    /// The firmware decides.
    #[default]
    Auto,
    Curve(CurveSetup),
    /// Gaming only.
    Target(Targets),
}

impl FanControl {
    pub fn check(&self, mode: Mode) -> Result<(), String> {
        match (self, mode) {
            (_, Mode::Turbo) => Err("Turbo always uses the firmware's own fan control".into()),
            (FanControl::Target(_), Mode::Quiet) => Err("target temperatures are a Gaming feature".into()),
            (FanControl::Target(t), _) => t.check(),
            (FanControl::Curve(c), _) => c.check(),
            (FanControl::Auto, _) => Ok(()),
        }
    }
}

/// The temperature a fan follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Whichever chip is hotter.
    Hotter,
    Cpu,
    Gpu,
    /// A CPU curve and a GPU curve; the higher speed wins.
    Separate,
}

/// One fan's rule. With `Separate`, `curve` is the CPU curve and `gpu_curve` the GPU's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FanRule {
    pub source: Source,
    pub curve: Curve,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_curve: Option<Curve>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CurveSetup {
    /// Both fans at the same speed (default). When false, `fan2` gives fan 2 its own rule.
    #[serde(default = "yes")]
    pub linked: bool,
    pub source: Source,
    pub curve: Curve,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_curve: Option<Curve>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fan2: Option<FanRule>,
}

fn yes() -> bool {
    true
}

impl FanRule {
    fn check(&self) -> Result<(), String> {
        self.curve.check()?;
        match (self.source, &self.gpu_curve) {
            (Source::Separate, Some(g)) => g.check().map_err(|e| format!("GPU curve: {e}")),
            (Source::Separate, None) => Err("separate curves need a GPU curve as well".into()),
            (_, Some(_)) => Err("a GPU curve is used only with separate curves".into()),
            (_, None) => Ok(()),
        }
    }

    /// The curve loaded into fan `fan`'s table (0: fan 1, which the firmware runs from the CPU;
    /// 1: fan 2, run from the GPU).
    pub fn table_curve(&self, fan: usize) -> &Curve {
        match (&self.gpu_curve, fan) {
            (Some(g), 1) => g,
            _ => &self.curve,
        }
    }

    /// The speed this rule wants at these temperatures.
    pub fn wanted(&self, cpu_c: u8, gpu_c: u8) -> u8 {
        match self.source {
            Source::Hotter => self.curve.percent_at(cpu_c.max(gpu_c)),
            Source::Cpu => self.curve.percent_at(cpu_c),
            Source::Gpu => self.curve.percent_at(gpu_c),
            Source::Separate => {
                let g = self.gpu_curve.as_ref().map_or(0, |g| g.percent_at(gpu_c));
                self.curve.percent_at(cpu_c).max(g)
            }
        }
    }

    /// Whether the service must raise fan `fan`'s table: true unless the rule follows the chip the
    /// firmware already runs that fan from.
    pub fn needs_service(&self, fan: usize) -> bool {
        !matches!((self.source, fan), (Source::Cpu, 0) | (Source::Gpu, 1))
    }
}

impl CurveSetup {
    pub fn check(&self) -> Result<(), String> {
        self.rules()[0].check()?;
        match (self.linked, &self.fan2) {
            (true, Some(_)) => Err("fan 2 has its own rule only when the fans are not linked".into()),
            (false, None) => Err("unlinked fans need a rule for fan 2".into()),
            (false, Some(r)) => r.check().map_err(|e| format!("fan 2: {e}")),
            (true, None) => Ok(()),
        }
    }

    /// Each fan's rule.
    pub fn rules(&self) -> [FanRule; 2] {
        let fan1 =
            FanRule { source: self.source, curve: self.curve.clone(), gpu_curve: self.gpu_curve.clone() };
        let fan2 = self.fan2.clone().filter(|_| !self.linked).unwrap_or_else(|| fan1.clone());
        [fan1, fan2]
    }
}

/// The table both fans get under target temperatures, which the service then raises: quiet when
/// cool, and still safe if the service stops.
pub fn target_base_curve() -> Curve {
    Curve(vec![Point(20, 30), Point(60, 35), Point(70, 45), Point(78, 60)])
}
