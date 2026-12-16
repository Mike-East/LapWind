//! The Dashboard: mode, readings, the last hour, and what keeps the laptop safe.

use eframe::egui::{self, CursorIcon, RichText, Sense, Shadow, Stroke, StrokeKind, Ui, pos2, vec2};
use lapwind_core::{
    control::{FanControl, Source},
    curve::MIN_PERCENT,
    fan::Mode,
    keyboard::Effect,
    protocol::{Request, Status},
    safety::{FULL_SPEED_AT_C, Reason, Verdict},
    settings::{KeyboardLight, LightbarLight, Lighting, Settings},
};

use crate::{
    graph::{self, FanStyle},
    icons::Icon,
    kit::{self, CardStyle, Swatch},
    link::{Link, Shared},
    theme::{self, *},
};

/// What the fans do in a mode, in a few words.
pub fn describe_fans(mode: Mode, settings: Option<&Settings>) -> String {
    let Some(control) = settings.and_then(|s| s.fans.get(mode)) else {
        return match mode {
            Mode::Turbo => "Both fans at 100%".into(),
            _ => "Firmware automatic".into(),
        };
    };
    match control {
        FanControl::Auto => "Firmware automatic".into(),
        FanControl::Curve(c) => {
            let source = match c.source {
                Source::Hotter => "CPU and GPU pinned",
                Source::Separate => "separate CPU and GPU curves",
                Source::Cpu => "CPU only",
                Source::Gpu => "GPU only",
            };
            let fans = if c.linked { "" } else { " · fans separate" };
            format!("Your curve · {source}{fans}")
        }
        FanControl::Target(t) => format!("Targets · CPU {} °C · GPU {} °C", t.cpu_c, t.gpu_c),
    }
}

/// A mode's lighting, in a few words.
pub fn describe_lighting(lighting: Option<&Lighting>) -> String {
    let Some(l) = lighting else { return "lighting not set yet".into() };
    let keyboard = match l.keyboard {
        KeyboardLight::Off => "keyboard off".to_string(),
        KeyboardLight::Colour { colour, .. } => format!("keyboard {colour}, static"),
        KeyboardLight::Effect { effect, .. } => {
            format!("keyboard {}", effect_name(effect).to_lowercase())
        }
    };
    let bar = match l.lightbar {
        LightbarLight::Off => "light bar off",
        LightbarLight::Colour { .. } => "light bar on",
        LightbarLight::Rainbow => "light bar rainbow",
    };
    format!("{keyboard}, {bar}")
}

pub fn effect_name(e: Effect) -> &'static str {
    match e {
        Effect::Static => "Static",
        Effect::Breathing => "Breathing",
        Effect::Wave => "Wave",
        Effect::Reactive => "Reactive",
        Effect::Rainbow => "Rainbow",
        Effect::Ripple => "Ripple",
        Effect::Marquee => "Marquee",
        Effect::Raindrop => "Raindrop",
        Effect::Aurora => "Aurora",
        Effect::Fireworks => "Fireworks",
    }
}

pub fn verdict_text(v: Verdict) -> Option<String> {
    let why = |r: Reason| match r {
        Reason::Overheat => format!("a chip reached {FULL_SPEED_AT_C} °C"),
        Reason::BadReadings => "temperatures could not be read".into(),
        Reason::FanStalled => "a fan is far slower than asked".into(),
    };
    match v {
        Verdict::Normal => None,
        Verdict::FullSpeed(r) => Some(format!("Both fans at full speed: {}", why(r))),
        Verdict::FirmwareOnly(r) => Some(format!("Firmware in charge: {}", why(r))),
    }
}

pub fn show(ui: &mut Ui, link: &Link, s: &Shared) {
    let status = s.status.as_ref();
    let settings = s.settings.as_ref();
    let mode = status.map(|st| st.mode);

    let subtitle = match mode {
        Some(m) => format!("{} mode · {}", m.name(), describe_fans(m, settings).to_lowercase()),
        None => "Not connected to the service".into(),
    };
    kit::page_header(ui, "Dashboard", &subtitle, |ui| {
        if kit::secondary(ui, "Reset to firmware automatic", status.is_some(), 44.0).clicked() {
            link.send(Request::Reset);
        }
    });

    // Modes.
    kit::row(ui, "modes", &[1.0, 1.0, 1.0], |i, ui, height| {
        let m = Mode::ALL[i];
        let on = mode == Some(m);
        if mode_card(ui, m, &describe_fans(m, settings), on, height).clicked() && !on && status.is_some() {
            link.send(Request::SetMode { mode: m });
        }
    });

    readings(ui, status, settings);

    kit::row(ui, "history", &[3.0, 1.15], |i, ui, height| {
        if i == 0 {
            kit::card_with(ui, CardStyle::default(), height, |ui| {
                kit::card_header(ui, "Last hour", |ui| {
                    kit::legend(
                        ui,
                        &[
                            (Swatch::Line(CPU), "CPU °C"),
                            (Swatch::Line(GPU), "GPU °C"),
                            (Swatch::Dashed(TEXT), "Fan %"),
                        ],
                    );
                });
                graph::history(ui, &s.history, 60, None, FanStyle::Dashed, 230.0);
            });
        } else {
            kit::card_with(ui, CardStyle::default(), height, |ui| {
                ui.label(theme::h2("Safety"));
                safety(ui, status);
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    if let Some(m) = mode {
                        let mut job = egui::text::LayoutJob::default();
                        job.append(&format!("Lighting for {}: ", m.name()), 0.0, fmt(MUTED));
                        job.append(
                            &describe_lighting(settings.and_then(|s| s.lighting.in_use(m))),
                            0.0,
                            fmt(TEXT),
                        );
                        ui.add(egui::Label::new(job).wrap());
                    }
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().rect_filled(r, 0.0, BORDER);
                });
            });
        }
    });

    if let Some(w) = status.and_then(|s| s.warnings.last()) {
        kit::card_with(ui, CardStyle::tinted(alpha(ORANGE, 0x66)), 0.0, |ui| {
            ui.label(theme::h2("Last warning"));
            ui.label(body(&w.text).color(ORANGE_SOFT));
        });
    }
}

fn fmt(colour: egui::Color32) -> egui::TextFormat {
    egui::TextFormat { font_id: text_font(13.0), color: colour, ..Default::default() }
}

/// A mode card: the name in capitals, what the fans do beneath; lit in the mode's colour when
/// chosen.
fn mode_card(ui: &mut Ui, m: Mode, sub: &str, on: bool, height: f32) -> egui::Response {
    let colour = theme::mode_colour(m);
    let width = ui.available_width();
    let sub_galley = ui.painter().layout(
        sub.to_string(),
        text_font(13.0),
        if on { TEXT_SOFT } else { MUTED },
        width - 40.0,
    );
    let h = (18.0 + 28.0 + 4.0 + sub_galley.size().y + 18.0).max(height);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, h), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter();
    if on {
        p.add(Shadow { offset: [0, 0], blur: 24, spread: 0, color: alpha(colour, 0x33) }.as_shape(rect, 10));
        let fill = match m {
            Mode::Quiet => CYAN_DIM,
            Mode::Gaming => ORANGE_DIM,
            Mode::Turbo => RED_DIM,
        };
        p.rect(rect, 10.0, fill, Stroke::new(1.0, colour), StrokeKind::Inside);
    } else {
        let fill = if resp.hovered() { HOVER } else { CARD };
        p.rect(
            rect,
            10.0,
            fill,
            Stroke::new(1.0, if resp.hovered() { BORDER_STRONG } else { BORDER }),
            StrokeKind::Inside,
        );
    }
    let name = RichText::new(m.name().to_uppercase()).font(display(20.0)).extra_letter_spacing(1.2);
    let name = egui::WidgetText::from(name).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        display(20.0),
    );
    let top = rect.top() + 18.0;
    ui.painter().galley(pos2(rect.left() + 20.0, top), name, if on { colour } else { TEXT });
    ui.painter().galley(pos2(rect.left() + 20.0, top + 32.0), sub_galley, TEXT_SOFT);
    resp
}

fn readings(ui: &mut Ui, status: Option<&Status>, settings: Option<&Settings>) {
    let r = status.and_then(|s| s.reading);
    // The chip the fans answer to: the hotter one, unless a target says otherwise.
    let driver = match (status.and_then(|s| s.fans.targets), r) {
        (Some([c, g]), _) => Some(if c.demand >= g.demand { 0 } else { 1 }),
        (None, Some(r)) => Some(if r.cpu_c >= r.gpu_c { 0 } else { 1 }),
        _ => None,
    };
    let linked =
        status.and_then(|s| settings.and_then(|set| set.fans.get(s.mode))).is_some_and(|c| match c {
            FanControl::Curve(c) => c.linked,
            FanControl::Target(t) => t.linked,
            FanControl::Auto => false,
        });
    kit::row(ui, "readings", &[1.0, 1.0, 1.0, 1.0], |i, ui, height| {
        kit::card_with(ui, CardStyle::default().margin(18, 16), height, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            if i < 2 {
                let (name, t, colour, part) = [
                    ("CPU", r.map(|r| r.cpu_c), CPU, "Ryzen 7 5800H"),
                    ("GPU", r.map(|r| r.gpu_c), GPU, "RTX 3060 Laptop"),
                ][i];
                ui.label(caps(name));
                big_number(ui, t.map_or("--".into(), |t| t.to_string()), "°C", colour, colour, 20.0);
                ui.label(if driver == Some(i) {
                    small("Setting the fan speed", colour)
                } else {
                    small(part, MUTED)
                });
            } else {
                let fan = i - 2;
                ui.label(caps(if fan == 0 { "Fan 1 · CPU side" } else { "Fan 2 · GPU side" }));
                let rpm = r.map_or("--".into(), |r| theme::thousands(u32::from(r.fan_rpm[fan])));
                big_number(ui, rpm, "rpm", TEXT, MUTED, 16.0);
                ui.add_space(2.0);
                let pct = r.map_or(0, |r| r.fan_percent[fan]);
                let bar =
                    if status.is_some_and(|s| !matches!(s.safety, Verdict::Normal)) { RED } else { CYAN };
                kit::bar(ui, f32::from(pct) / 100.0, bar);
                ui.add_space(2.0);
                let mut duty = r.map_or("--".into(), |r| format!("{}% duty", r.fan_percent[fan]));
                if fan == 1 && linked {
                    duty.push_str(" · linked to fan 1");
                }
                ui.label(small(duty, MUTED));
            }
        });
    });
}

/// A reading in the design's large numbers, with its unit smaller.
fn big_number(
    ui: &mut Ui,
    value: String,
    unit: &str,
    colour: egui::Color32,
    unit_colour: egui::Color32,
    unit_size: f32,
) {
    let mut job = egui::text::LayoutJob::default();
    job.append(&value, 0.0, egui::TextFormat { font_id: display(40.0), color: colour, ..Default::default() });
    job.append(
        &format!(" {unit}"),
        0.0,
        egui::TextFormat {
            font_id: display(unit_size),
            color: unit_colour,
            valign: egui::Align::BOTTOM,
            ..Default::default()
        },
    );
    ui.label(job);
}

fn safety(ui: &mut Ui, status: Option<&Status>) {
    let Some(s) = status else {
        ui.label(muted("Not connected to the service"));
        return;
    };
    let ok = |ui: &mut Ui, text: &str| kit::icon_line(ui, Icon::Check, CYAN, body(text));
    let warn =
        |ui: &mut Ui, text: &str| kit::icon_line(ui, Icon::ArrowUp, ORANGE, body(text).color(ORANGE_SOFT));
    if let Some(text) = verdict_text(s.safety) {
        warn(ui, &text);
    }
    if s.fans.active {
        ok(ui, "Curve loaded into firmware and read back");
        ok(ui, &format!("Fans never below {MIN_PERCENT}%"));
    } else if s.fans.applying {
        warn(ui, "Loading the fan tables");
    } else {
        ok(ui, "Firmware runs the fans");
    }
    ok(ui, &format!("Full speed at {FULL_SPEED_AT_C} °C on either chip"));
    if let Some(targets) = s.fans.targets {
        for (name, t) in ["CPU", "GPU"].iter().zip(targets) {
            if t.unreachable {
                warn(ui, &format!("{name} above target, fans at maximum"));
            }
        }
    }
}
