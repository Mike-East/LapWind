//! Lighting: one keyboard and light bar setting for every mode, or (an advanced choice) one for
//! each mode. A mode not in use is shown on the keys while it is edited.

use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, Rect, Sense, Shadow, Stroke, StrokeKind, Ui, pos2, vec2};
use lapwind_core::{
    Rgb,
    fan::Mode,
    keyboard::{Direction, Effect, PaletteColour},
    protocol::Request,
    settings::{KeyboardLight, LightbarLight, Lighting},
};

use crate::{
    dashboard::effect_name,
    kit::{self, CardStyle},
    link::{Link, Shared},
    theme::*,
};

/// The keyboard's brightest setting.
const MAX_BRIGHTNESS: u8 = 50;
const MAX_SPEED: u8 = 10;
const EFFECTS: [Effect; 9] = [
    Effect::Breathing,
    Effect::Wave,
    Effect::Rainbow,
    Effect::Reactive,
    Effect::Ripple,
    Effect::Marquee,
    Effect::Raindrop,
    Effect::Aurora,
    Effect::Fireworks,
];
const PALETTE: [PaletteColour; 8] = [
    PaletteColour::Red,
    PaletteColour::Orange,
    PaletteColour::Yellow,
    PaletteColour::Green,
    PaletteColour::Blue,
    PaletteColour::Teal,
    PaletteColour::Purple,
    PaletteColour::Random,
];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Keys {
    Off,
    Static,
    Effect(Effect),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Bar {
    Off,
    Colour,
    Rainbow,
}

#[derive(Debug, Clone)]
struct Draft {
    keys: Keys,
    colour: [u8; 3],
    brightness: u8,
    speed: u8,
    palette: PaletteColour,
    direction: Direction,
    bar: Bar,
    bar_colour: [u8; 3],
    from: Option<Lighting>,
}

impl Draft {
    fn new(from: Option<&Lighting>) -> Draft {
        let mut d = Draft {
            keys: Keys::Static,
            colour: [0x22, 0xD3, 0xEE],
            brightness: 35,
            speed: 5,
            palette: PaletteColour::Random,
            direction: Direction::Right,
            bar: Bar::Colour,
            bar_colour: [0x22, 0xD3, 0xEE],
            from: from.cloned(),
        };
        if let Some(l) = from {
            match l.keyboard {
                KeyboardLight::Off => d.keys = Keys::Off,
                KeyboardLight::Colour { colour, brightness } => {
                    d.keys = Keys::Static;
                    d.colour = [colour.r, colour.g, colour.b];
                    d.brightness = brightness;
                }
                KeyboardLight::Effect { effect, brightness, speed, colour, direction } => {
                    d.keys = Keys::Effect(effect);
                    d.brightness = brightness;
                    d.speed = speed;
                    d.palette = colour;
                    d.direction = direction;
                }
            }
            match l.lightbar {
                LightbarLight::Off => d.bar = Bar::Off,
                LightbarLight::Rainbow => d.bar = Bar::Rainbow,
                LightbarLight::Colour { colour } => {
                    d.bar = Bar::Colour;
                    d.bar_colour = [colour.r, colour.g, colour.b];
                }
            }
        }
        d
    }

    fn lighting(&self) -> Lighting {
        let rgb = |c: [u8; 3]| Rgb { r: c[0], g: c[1], b: c[2] };
        let keyboard = match self.keys {
            Keys::Off => KeyboardLight::Off,
            Keys::Static => KeyboardLight::Colour { colour: rgb(self.colour), brightness: self.brightness },
            Keys::Effect(effect) => KeyboardLight::Effect {
                effect,
                brightness: self.brightness,
                speed: self.speed,
                colour: self.palette,
                direction: self.direction,
            },
        };
        let lightbar = match self.bar {
            Bar::Off => LightbarLight::Off,
            Bar::Colour => LightbarLight::Colour { colour: rgb(self.bar_colour) },
            Bar::Rainbow => LightbarLight::Rainbow,
        };
        Lighting { keyboard, lightbar }
    }

    /// Differs from what is saved; with nothing saved yet, always.
    fn changed(&self) -> bool {
        self.from.as_ref() != Some(&self.lighting())
    }
}

/// How long an edit must rest before it is previewed on the keys: a slider being dragged would
/// otherwise send a keyboard write for every step.
const PREVIEW_REST: Duration = Duration::from_millis(300);

/// What the keys should show for the page, with the mode in use when it was decided: a preview
/// the service ended by a mode change is sent again.
type PreviewKey = (Option<Mode>, Option<Lighting>);

pub struct LightingPage {
    /// The mode being edited while per-mode lighting is on.
    mode: Mode,
    chosen: bool,
    /// Quiet, Gaming, Turbo, then the lighting for every mode.
    drafts: [Option<Draft>; 4],
    /// The colour picker is open: for the keyboard (false) or the light bar (true).
    picking: Option<bool>,
    /// The preview the page wants, set as it is drawn, and when that last changed.
    wanted: PreviewKey,
    wanted_since: Instant,
    /// The preview last sent; `None` when unknown, so the next one is sent whatever it is.
    sent: Option<PreviewKey>,
}

impl Default for LightingPage {
    fn default() -> LightingPage {
        LightingPage {
            mode: Mode::Quiet,
            chosen: false,
            drafts: [None, None, None, None],
            picking: None,
            wanted: (None, None),
            wanted_since: Instant::now(),
            sent: Some((None, None)),
        }
    }
}

/// The lighting for every mode.
const ALL: usize = 3;

fn slot(mode: Mode) -> usize {
    match mode {
        Mode::Quiet => 0,
        Mode::Gaming => 1,
        Mode::Turbo => 2,
    }
}

fn palette_rgb(p: PaletteColour) -> Option<Color32> {
    Some(match p {
        PaletteColour::Red => Color32::from_rgb(255, 40, 40),
        PaletteColour::Orange => Color32::from_rgb(255, 120, 20),
        PaletteColour::Yellow => Color32::from_rgb(255, 210, 40),
        PaletteColour::Green => Color32::from_rgb(40, 220, 90),
        PaletteColour::Blue => Color32::from_rgb(40, 90, 255),
        PaletteColour::Teal => Color32::from_rgb(30, 220, 220),
        PaletteColour::Purple => Color32::from_rgb(170, 60, 255),
        PaletteColour::Random => return None,
    })
}

/// The effects that take a colour from the palette (the others run through all colours).
fn uses_colour(e: Effect) -> bool {
    !matches!(e, Effect::Wave | Effect::Rainbow | Effect::Marquee)
}

fn rainbow(i: f32) -> Color32 {
    let h = i.rem_euclid(1.0);
    egui::ecolor::Hsva::new(h, 0.85, 1.0, 1.0).into()
}

/// Colours offered for a single colour, as the keyboard shows them best: fully saturated.
const PRESETS: [([u8; 3], &str); 8] = [
    ([0x00, 0xE5, 0xFF], "Cyan"),
    ([0x00, 0x40, 0xFF], "Blue"),
    ([0x9A, 0x00, 0xFF], "Purple"),
    ([0xFF, 0x00, 0x00], "Red"),
    ([0xFF, 0x60, 0x00], "Orange"),
    ([0xFF, 0xD0, 0x00], "Yellow"),
    ([0x00, 0xFF, 0x40], "Green"),
    ([0xFF, 0xFF, 0xFF], "White"),
];

fn rgb32(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

impl LightingPage {
    fn sync(&mut self, s: &Shared) {
        if !self.chosen
            && let Some(st) = &s.status
        {
            self.chosen = true;
            self.mode = st.mode;
        }
        let Some(settings) = &s.settings else { return };
        for (i, d) in self.drafts.iter_mut().enumerate() {
            let stored =
                if i == ALL { settings.lighting.all.as_ref() } else { settings.lighting.get(Mode::ALL[i]) };
            if d.as_ref().is_none_or(|d| !d.changed() && d.from.as_ref() != stored) {
                *d = Some(Draft::new(stored));
            }
        }
    }

    /// Keeps the keys in step with the page: the mode being edited while it is not the mode in
    /// use and the page is showing, otherwise the lighting in use. Runs every frame, also while
    /// the window is hidden.
    pub fn keep_preview(&mut self, ctx: &egui::Context, link: &Link, showing: bool) {
        if !showing {
            self.set_wanted((None, None));
        }
        // Nothing previewed before or now: nothing to undo, whatever the mode.
        let idle = self.wanted.1.is_none() && self.sent.as_ref().is_some_and(|s| s.1.is_none());
        if idle || self.sent.as_ref() == Some(&self.wanted) {
            self.sent = Some(self.wanted.clone());
            return;
        }
        // Going back is sent at once; a new preview once the edit rests.
        if self.wanted.1.is_some() && self.wanted_since.elapsed() < PREVIEW_REST {
            ctx.request_repaint_after(PREVIEW_REST);
            return;
        }
        link.send(Request::PreviewLighting { lighting: self.wanted.1.clone() });
        self.sent = Some(self.wanted.clone());
    }

    fn set_wanted(&mut self, w: PreviewKey) {
        if w != self.wanted {
            self.wanted = w;
            self.wanted_since = Instant::now();
        }
    }

    pub fn show(&mut self, ui: &mut Ui, link: &Link, s: &Shared) {
        self.sync(s);
        let per_mode = s.settings.as_ref().is_some_and(|x| x.lighting.per_mode);
        let in_use_mode = s.status.as_ref().map(|st| st.mode);
        let mut pick = None;
        let current = self.mode;
        let subtitle = if per_mode {
            "Each mode has its own lighting; switching modes changes the lights."
        } else {
            "One lighting for every mode."
        };
        kit::page_header(ui, "Lighting", subtitle, |ui| {
            if per_mode {
                pick = kit::segmented(ui, &["Quiet", "Gaming", "Turbo"], slot(current), mode_colour(current));
            }
        });
        if let Some(i) = pick {
            self.mode = Mode::ALL[i];
            self.picking = None;
        }
        let target = per_mode.then_some(self.mode);
        let Some(d) = self.drafts[target.map_or(ALL, slot)].as_mut() else {
            ui.label(muted("Waiting for the service"));
            return;
        };

        preview(ui, d, target);

        let picking = &mut self.picking;
        kit::row(ui, "lighting", &[2.0, 1.0], |i, ui, height| {
            kit::card_with(ui, CardStyle::default(), height, |ui| {
                if i == 0 {
                    keyboard_card(ui, d, picking);
                } else {
                    bar_card(ui, d, picking);
                }
            });
        });

        // The lighting the lights show now is the one being edited.
        let in_use = match target {
            None => true,
            Some(m) => in_use_mode == Some(m),
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let label = match target {
                Some(m) if !in_use => format!("Save for {}", m.name()),
                _ => "Apply".to_string(),
            };
            // For the lighting in use Apply always works, so the same setting can be sent again.
            if kit::primary(ui, &label, s.status.is_some() && (in_use || d.changed())).clicked() {
                let lighting = d.lighting();
                link.send(Request::SetLighting { mode: target, lighting: lighting.clone() });
                d.from = Some(lighting);
            }
            if kit::secondary(ui, "Undo changes", d.changed() && d.from.is_some(), 46.0).clicked() {
                *d = Draft::new(d.from.clone().as_ref());
            }
            let note = match (target, in_use_mode) {
                (None, _) => "Used in every mode.".to_string(),
                (Some(m), _) if in_use => format!("{} is in use, so Apply changes the lights now.", m.name()),
                (Some(m), Some(now)) => {
                    format!(
                        "The keys show {} while you edit; back to {} when you leave.",
                        m.name(),
                        now.name()
                    )
                }
                (Some(m), None) => format!("Used when you switch to {}.", m.name()),
            };
            ui.label(small(note, MUTED));
        });
        let wanted = if in_use { None } else { Some(d.lighting()) };
        self.set_wanted((in_use_mode, wanted));

        // The advanced choice, kept apart at the foot of the page.
        ui.add_space(6.0);
        kit::card_with(ui, CardStyle::default(), 0.0, |ui| {
            ui.horizontal(|ui| {
                ui.label(caps("Advanced"));
                ui.add_space(8.0);
                let mut on = per_mode;
                if kit::checkbox(ui, &mut on, "Different lighting for each mode") && s.settings.is_some() {
                    link.send(Request::SetLightingPerMode { on });
                    // The service ends any preview when this changes.
                    self.sent = None;
                    if on && let Some(m) = in_use_mode {
                        self.mode = m;
                    }
                }
            });
            let text = if per_mode {
                "Each mode keeps its own keyboard and light bar setting. Switching it off uses the lighting for every mode again; the modes' own settings are kept."
            } else {
                "Off: the lighting above is used in every mode. On: each mode starts with a copy of it, which you can then change."
            };
            ui.label(small(text, MUTED));
        });
    }
}

fn keyboard_card(ui: &mut Ui, d: &mut Draft, picking: &mut Option<bool>) {
    ui.label(h2("Keyboard"));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for (k, label) in [(Keys::Off, "Off"), (Keys::Static, "Static")] {
            if kit::chip(ui, label, d.keys == k).clicked() {
                d.keys = k;
            }
        }
        for e in EFFECTS {
            if kit::chip(ui, effect_name(e), d.keys == Keys::Effect(e)).clicked() {
                d.keys = Keys::Effect(e);
            }
        }
    });
    if d.keys == Keys::Off {
        ui.label(small("The keyboard light turns off in this mode.", MUTED));
        return;
    }

    ui.columns(2, |cols| {
        let mut pct = (u32::from(d.brightness) * 100 / u32::from(MAX_BRIGHTNESS)) as u8;
        if kit::labelled_slider(&mut cols[0], &format!("Brightness · {pct}%"), &mut pct, 0, 100, CYAN) {
            d.brightness = (u32::from(pct) * u32::from(MAX_BRIGHTNESS)).div_ceil(100) as u8;
        }
        if let Keys::Effect(_) = d.keys {
            let mut speed = d.speed;
            if kit::labelled_slider(
                &mut cols[1],
                &format!("Speed · {speed} of {MAX_SPEED}"),
                &mut speed,
                0,
                MAX_SPEED,
                CYAN,
            ) {
                d.speed = speed;
            }
        }
    });

    match d.keys {
        Keys::Static => {
            ui.label(small("Colour", TEXT_2));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                for (c, name) in PRESETS {
                    if kit::swatch(ui, rgb32(c), d.colour == c, name).clicked() {
                        d.colour = c;
                    }
                }
                let custom = !PRESETS.iter().any(|(c, _)| *c == d.colour);
                if custom {
                    kit::swatch(ui, rgb32(d.colour), true, "Your colour");
                }
                if kit::add_swatch(ui).clicked() {
                    *picking = if *picking == Some(false) { None } else { Some(false) };
                }
            });
            if *picking == Some(false) {
                colour_picker(ui, &mut d.colour);
            }
        }
        Keys::Effect(e) => {
            if uses_colour(e) {
                ui.label(small("Colour", TEXT_2));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                    for p in PALETTE {
                        match palette_rgb(p) {
                            Some(c) => {
                                if kit::swatch(ui, c, d.palette == p, &format!("{p:?}")).clicked() {
                                    d.palette = p;
                                }
                            }
                            None => {
                                if kit::chip(ui, "Random", d.palette == p).clicked() {
                                    d.palette = p;
                                }
                            }
                        }
                    }
                });
            }
            if e == Effect::Wave {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(small("Direction", TEXT_2));
                    for (dir, label) in [
                        (Direction::Right, "Right"),
                        (Direction::Left, "Left"),
                        (Direction::Up, "Up"),
                        (Direction::Down, "Down"),
                    ] {
                        if kit::chip(ui, label, d.direction == dir).clicked() {
                            d.direction = dir;
                        }
                    }
                });
            }
        }
        _ => {}
    }
}

fn bar_card(ui: &mut Ui, d: &mut Draft, picking: &mut Option<bool>) {
    ui.label(h2("Light bar"));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for (b, label) in [(Bar::Off, "Off"), (Bar::Colour, "Colour"), (Bar::Rainbow, "Rainbow")] {
            if kit::chip(ui, label, d.bar == b).clicked() {
                d.bar = b;
            }
        }
    });
    if d.bar == Bar::Colour {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
            for (c, name) in PRESETS {
                if kit::swatch(ui, rgb32(c), d.bar_colour == c, name).clicked() {
                    d.bar_colour = c;
                }
            }
            if !PRESETS.iter().any(|(c, _)| *c == d.bar_colour) {
                kit::swatch(ui, rgb32(d.bar_colour), true, "Your colour");
            }
            if kit::add_swatch(ui).clicked() {
                *picking = if *picking == Some(true) { None } else { Some(true) };
            }
        });
        if *picking == Some(true) {
            colour_picker(ui, &mut d.bar_colour);
        }
        if d.keys == Keys::Static
            && d.bar_colour != d.colour
            && kit::small_button(ui, "Match the keyboard", true).clicked()
        {
            d.bar_colour = d.colour;
        }
    }
}

fn colour_picker(ui: &mut Ui, colour: &mut [u8; 3]) {
    let mut c = rgb32(*colour);
    if egui::color_picker::color_picker_color32(ui, &mut c, egui::color_picker::Alpha::Opaque) {
        *colour = [c.r(), c.g(), c.b()];
    }
}

/// The keyboard (6 rows of 21 keys) and the light bar, lit as the setting will look: colours at
/// the chosen brightness, effects as a still.
fn preview(ui: &mut Ui, d: &Draft, mode: Option<Mode>) {
    let width = ui.available_width();
    let key = ((width - 104.0) / 21.0).clamp(18.0, 30.0);
    let kb_w = key * 21.0;
    // Deck, gap, light bar, gap, caption.
    let height = 20.0 + key * 6.0 + 24.0 + 22.0 + 10.0 + 14.0 + 16.0 + 12.0;
    let (outer, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let p = ui.painter_at(outer.expand(8.0));
    p.rect(outer, 10.0, CARD, Stroke::new(1.0, BORDER), StrokeKind::Inside);

    let deck = Rect::from_min_size(
        pos2(outer.center().x - (kb_w + 24.0) / 2.0, outer.top() + 20.0),
        vec2(kb_w + 24.0, key * 6.0 + 24.0),
    );
    p.rect_filled(deck, 10.0, Color32::from_rgb(0x12, 0x16, 0x1E));

    let level = match d.keys {
        Keys::Off => 0.0,
        _ => f32::from(d.brightness) / f32::from(MAX_BRIGHTNESS),
    };
    let key_bg = Color32::from_rgb(0x18, 0x1E, 0x28);
    for r in 0..6 {
        for c in 0..21 {
            let light = match d.keys {
                Keys::Off => None,
                Keys::Static => Some(rgb32(d.colour)),
                Keys::Effect(e) if uses_colour(e) => {
                    Some(palette_rgb(d.palette).unwrap_or_else(|| rainbow((c * 7 + r * 13) as f32 / 37.0)))
                }
                Keys::Effect(_) => Some(rainbow((c as f32 + r as f32 * 1.5) / 24.0)),
            };
            let min = pos2(deck.left() + 12.0 + c as f32 * key, deck.top() + 12.0 + r as f32 * key);
            let k = Rect::from_min_size(min + vec2(2.0, 2.0), vec2(key - 4.0, key - 4.0));
            match light {
                Some(colour) => {
                    let lit = colour.gamma_multiply(level);
                    p.add(
                        Shadow {
                            offset: [0, 2],
                            blur: 10,
                            spread: 0,
                            color: alpha(colour, (110.0 * level) as u8),
                        }
                        .as_shape(k, 4),
                    );
                    p.rect_filled(k, 4.0, key_bg.lerp_to_gamma(colour, 0.22 * level));
                    let edge = Rect::from_min_max(
                        pos2(k.left() + 1.0, k.bottom() - 3.0),
                        pos2(k.right() - 1.0, k.bottom()),
                    );
                    p.rect_filled(edge, 2.0, lit);
                }
                None => {
                    p.rect(k, 4.0, key_bg, Stroke::new(1.0, BORDER), StrokeKind::Inside);
                }
            }
        }
    }

    let bar = Rect::from_center_size(pos2(outer.center().x, deck.bottom() + 27.0), vec2(kb_w + 24.0, 10.0));
    match d.bar {
        Bar::Off => {
            p.rect(bar, 5.0, key_bg, Stroke::new(1.0, BORDER), StrokeKind::Inside);
        }
        Bar::Colour => {
            let c = rgb32(d.bar_colour);
            p.add(Shadow { offset: [0, 0], blur: 24, spread: 2, color: alpha(c, 0x88) }.as_shape(bar, 5));
            p.rect_filled(bar, 5.0, c);
        }
        Bar::Rainbow => {
            let n = 60;
            let w = bar.width() / n as f32;
            for i in 0..n {
                let seg = Rect::from_min_size(
                    pos2(bar.left() + i as f32 * w, bar.top()),
                    vec2(w + 0.5, bar.height()),
                );
                p.rect_filled(seg, 0.0, rainbow(i as f32 / n as f32));
            }
        }
    }

    let keys = match d.keys {
        Keys::Off => "keyboard off".to_string(),
        Keys::Static => format!(
            "keyboard {} at {}%",
            PRESETS.iter().find(|(c, _)| *c == d.colour).map_or_else(
                || format!("#{:02X}{:02X}{:02X}", d.colour[0], d.colour[1], d.colour[2]),
                |(_, n)| n.to_lowercase()
            ),
            u32::from(d.brightness) * 100 / u32::from(MAX_BRIGHTNESS)
        ),
        Keys::Effect(e) => format!(
            "keyboard {} at {}%",
            effect_name(e).to_lowercase(),
            u32::from(d.brightness) * 100 / u32::from(MAX_BRIGHTNESS)
        ),
    };
    let bar_text = match d.bar {
        Bar::Off => "light bar off",
        Bar::Colour => "light bar on",
        Bar::Rainbow => "light bar rainbow",
    };
    p.text(
        pos2(outer.center().x, outer.bottom() - 18.0),
        Align2::CENTER_CENTER,
        format!("Preview for {}: {keys}, {bar_text}", mode.map_or("every mode", Mode::name)),
        text_font(12.0),
        MUTED,
    );
}
