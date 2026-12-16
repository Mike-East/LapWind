//! Fan curves: per mode, firmware automatic, a curve, or (Gaming) target temperatures. Edits are
//! a draft until tried; the service checks everything again before using it.

use eframe::egui::{
    self, Align2, CursorIcon, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use lapwind_core::{
    control::{CurveSetup, FanControl, FanRule, Source},
    curve::{Curve, FULL_FROM_C, HYSTERESIS_C, MAX_POINTS, MIN_PERCENT, POINT_TEMPS_C, Point},
    fan::Mode,
    protocol::{Request, TRIAL_S},
    safety::FULL_SPEED_AT_C,
    target::{TARGETS_C, Targets},
};

use crate::{
    graph::{self, FanStyle},
    icons::{self, Icon},
    kit::{self, CardStyle, Swatch},
    link::{Link, Shared},
    theme::*,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Auto,
    Curve,
    Target,
}

/// One mode's edits, and the setting they started from.
#[derive(Debug, Clone)]
struct Draft {
    kind: Kind,
    setup: CurveSetup,
    targets: Targets,
    from: FanControl,
}

impl Draft {
    fn new(from: &FanControl) -> Draft {
        let (kind, setup, targets) = match from {
            FanControl::Auto => (Kind::Auto, default_setup(), Targets::default()),
            FanControl::Curve(s) => (Kind::Curve, s.clone(), Targets::default()),
            FanControl::Target(t) => (Kind::Target, default_setup(), *t),
        };
        Draft { kind, setup, targets, from: from.clone() }
    }

    fn control(&self) -> FanControl {
        match self.kind {
            Kind::Auto => FanControl::Auto,
            Kind::Curve => FanControl::Curve(self.setup.clone()),
            Kind::Target => FanControl::Target(self.targets),
        }
    }

    fn changed(&self) -> bool {
        self.control() != self.from
    }
}

fn default_curve() -> Curve {
    Curve(vec![Point(40, 30), Point(55, 40), Point(65, 55), Point(75, 75), Point(84, 90)])
}

fn default_setup() -> CurveSetup {
    CurveSetup { linked: true, source: Source::Hotter, curve: default_curve(), gpu_curve: None, fan2: None }
}

pub struct CurvesPage {
    mode: Mode,
    /// Opened on the mode in use, once it is known.
    chosen: bool,
    drafts: [Option<Draft>; 2],
    /// The fan whose rule is edited (0 or 1) and, with separate curves, whether the GPU curve.
    fan: usize,
    gpu: bool,
}

impl Default for CurvesPage {
    fn default() -> CurvesPage {
        CurvesPage { mode: Mode::Quiet, chosen: false, drafts: [None, None], fan: 0, gpu: false }
    }
}

fn slot(mode: Mode) -> usize {
    usize::from(mode == Mode::Gaming)
}

impl CurvesPage {
    /// Takes the service's settings in, unless the user is part-way through an edit.
    fn sync(&mut self, s: &Shared) {
        if !self.chosen
            && let Some(st) = &s.status
        {
            self.chosen = true;
            if st.mode != Mode::Turbo {
                self.mode = st.mode;
            }
        }
        let Some(settings) = &s.settings else { return };
        for mode in [Mode::Quiet, Mode::Gaming] {
            let stored = settings.fans.get(mode).cloned().unwrap_or_default();
            let d = &mut self.drafts[slot(mode)];
            if d.as_ref().is_none_or(|d| !d.changed() && d.from != stored) {
                *d = Some(Draft::new(&stored));
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, link: &Link, s: &Shared) {
        self.sync(s);
        let in_use = s.status.as_ref().map(|st| st.mode);
        let subtitle = match in_use {
            Some(m) if m != self.mode => {
                format!("Each mode keeps its own setting. {} is in use now.", m.name())
            }
            Some(_) => "Each mode keeps its own setting. This mode is in use now.".into(),
            None => "Each mode keeps its own setting.".into(),
        };
        let mut pick = None;
        let current = self.mode;
        kit::page_header(ui, "Fan curves", &subtitle, |ui| {
            pick = kit::segmented(ui, &["Quiet", "Gaming"], slot(current), mode_colour(current));
        });
        if let Some(i) = pick {
            self.mode = [Mode::Quiet, Mode::Gaming][i];
        }
        trial_banner(ui, link, s);

        let mode = self.mode;
        let Some(draft) = self.drafts[slot(mode)].as_mut() else {
            ui.label(muted("Waiting for the service"));
            return;
        };

        kit::card_with(ui, CardStyle::default().margin(16, 14), 0.0, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(body("Run fans by").color(TEXT_2));
                ui.add_space(6.0);
                let mut kinds = vec![(Kind::Auto, "Firmware automatic"), (Kind::Curve, "Curve")];
                if mode == Mode::Gaming {
                    kinds.push((Kind::Target, "Target temperature"));
                }
                for (k, label) in kinds {
                    if kit::chip(ui, label, draft.kind == k).clicked() {
                        draft.kind = k;
                    }
                }
                let linked = match draft.kind {
                    Kind::Curve => Some(draft.setup.linked),
                    Kind::Target => Some(draft.targets.linked),
                    Kind::Auto => None,
                };
                if let Some(mut linked) = linked {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !kit::checkbox(ui, &mut linked, "Both fans at the same speed") {
                            return;
                        }
                        if draft.kind == Kind::Target {
                            draft.targets.linked = linked;
                        } else {
                            draft.setup.linked = linked;
                            let setup = &mut draft.setup;
                            setup.fan2 = if setup.linked {
                                None
                            } else {
                                Some(FanRule {
                                    source: setup.source,
                                    curve: setup.curve.clone(),
                                    gpu_curve: setup.gpu_curve.clone(),
                                })
                            };
                        }
                    });
                }
            });
            if draft.kind == Kind::Curve {
                curve_choices(ui, &mut draft.setup, &mut self.fan, &mut self.gpu);
            }
        });

        let reading = s.status.as_ref().and_then(|st| st.reading);
        match draft.kind {
            Kind::Auto => {
                kit::card(ui, |ui| {
                    ui.label(h2("Firmware automatic"));
                    ui.label(
                        body("The firmware runs the fans in this mode, with its own curve.").color(TEXT_SOFT),
                    );
                    kit::icon_line(
                        ui,
                        Icon::Check,
                        CYAN,
                        body(format!(
                            "Full speed at {FULL_SPEED_AT_C} °C still applies: the service watches the temperatures whatever runs the fans."
                        ))
                        .color(TEXT_2),
                    );
                });
            }
            Kind::Curve => {
                curve_cards(ui, &mut draft.setup, self.fan, self.gpu, reading.map(|r| (r.cpu_c, r.gpu_c)))
            }
            Kind::Target => target_cards(ui, &mut draft.targets, s),
        }

        let control = draft.control();
        let problem = control.check(mode).err();
        if let Some(p) = &problem {
            kit::note(ui, RED_DIM, alpha(RED, 0x88), |ui| {
                ui.label(small(format!("Cannot be used yet: {p}"), RED_TEXT));
            });
        }
        let connected = s.status.is_some();
        let changed = draft.changed();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let (label, trial) = match draft.kind {
                Kind::Auto => ("Use firmware automatic", false),
                Kind::Curve => ("Try curve", true),
                Kind::Target => ("Try targets", true),
            };
            if kit::primary(ui, label, connected && changed && problem.is_none()).clicked() {
                link.send(Request::SetFans { mode, control: control.clone(), trial });
                // Taken as the new starting point; the service's copy replaces it when it arrives.
                draft.from = control.clone();
            }
            if kit::secondary(ui, "Undo changes", changed, 46.0).clicked() {
                *draft = Draft::new(&draft.from.clone());
            }
            let auto_now = draft.from == FanControl::Auto;
            if draft.kind != Kind::Auto
                && kit::secondary(ui, "Use firmware automatic", connected && !auto_now, 46.0).clicked()
            {
                link.send(Request::SetFans { mode, control: FanControl::Auto, trial: false });
            }
            if draft.kind != Kind::Auto {
                ui.add(
                    egui::Label::new(small(
                        format!(
                            "A new setting runs for {TRIAL_S} s, then reverts unless you keep it. Full speed at {FULL_SPEED_AT_C} °C and the {MIN_PERCENT}% minimum always apply."
                        ),
                        MUTED,
                    ))
                    .wrap(),
                );
            }
        });
    }
}

fn trial_banner(ui: &mut Ui, link: &Link, s: &Shared) {
    let Some(st) = &s.status else { return };
    if let Some(left) = st.fans.trial_left_s {
        kit::note(ui, CYAN_DIM, CYAN, |ui| {
            ui.horizontal(|ui| {
                kit::icon_line(
                    ui,
                    Icon::Check,
                    CYAN,
                    body(format!("New fan setting on trial: undone in {left} s")).color(CYAN),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if kit::secondary(ui, "Keep it", true, 36.0).clicked() {
                        link.send(Request::KeepFans);
                    }
                });
            });
        });
    } else if st.fans.applying {
        kit::note(ui, CARD, BORDER, |ui| {
            ui.label(small(
                "Loading the fan setting into the controller. The first time after the service starts \
                 this can take up to a minute; the firmware runs the fans until then.",
                TEXT_2,
            ));
        });
    }
}

/// The curve's follow and fan choices, under "Run fans by".
fn curve_choices(ui: &mut Ui, setup: &mut CurveSetup, fan: &mut usize, gpu: &mut bool) {
    if setup.linked {
        *fan = 0;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        if !setup.linked {
            ui.label(body("Editing").color(TEXT_2));
            for (f, label) in [(0, "Fan 1 · CPU side"), (1, "Fan 2 · GPU side")] {
                if kit::chip(ui, label, *fan == f).clicked() {
                    *fan = f;
                }
            }
            ui.add_space(12.0);
        }
        ui.label(body("Follow").color(TEXT_2));
        let (source, curve, gpu_curve) = rule_mut(setup, *fan);
        for (s, label) in [
            (Source::Hotter, "Pinned: hotter chip"),
            (Source::Separate, "Separate CPU and GPU curves"),
            (Source::Cpu, "CPU only"),
            (Source::Gpu, "GPU only"),
        ] {
            if kit::chip(ui, label, *source == s).clicked() && *source != s {
                *source = s;
                // A GPU curve exists exactly when the source is "separate" (the core's rule).
                if s == Source::Separate {
                    gpu_curve.get_or_insert_with(|| curve.clone());
                } else {
                    *gpu_curve = None;
                }
            }
        }
        if *source == Source::Separate {
            ui.add_space(12.0);
            for (g, label) in [(false, "CPU curve"), (true, "GPU curve")] {
                if kit::chip(ui, label, *gpu == g).clicked() {
                    *gpu = g;
                }
            }
        } else {
            *gpu = false;
        }
    });
}

/// The rule being edited: fan 2's when the fans are separate and fan 2 is chosen.
fn rule_mut(setup: &mut CurveSetup, fan: usize) -> (&mut Source, &mut Curve, &mut Option<Curve>) {
    match (fan, setup.fan2.as_mut()) {
        (1, Some(r)) => (&mut r.source, &mut r.curve, &mut r.gpu_curve),
        _ => (&mut setup.source, &mut setup.curve, &mut setup.gpu_curve),
    }
}

fn edited_curve(setup: &mut CurveSetup, fan: usize, gpu: bool) -> &mut Curve {
    let (_, curve, gpu_curve) = rule_mut(setup, fan);
    match gpu_curve.as_mut() {
        Some(g) if gpu => g,
        _ => curve,
    }
}

fn curve_cards(ui: &mut Ui, setup: &mut CurveSetup, fan: usize, gpu: bool, temps: Option<(u8, u8)>) {
    let now_line = temps.map(|(cpu, gpu_c)| {
        let rule = setup.rules()[fan].clone();
        let wanted = rule.wanted(cpu, gpu_c);
        let why = match rule.source {
            Source::Hotter if cpu >= gpu_c => format!("CPU {cpu} °C is the hotter chip"),
            Source::Hotter => format!("GPU {gpu_c} °C is the hotter chip"),
            Source::Cpu => format!("CPU {cpu} °C sets the speed"),
            Source::Gpu => format!("GPU {gpu_c} °C sets the speed"),
            Source::Separate => format!("CPU {cpu} °C and GPU {gpu_c} °C, the higher curve wins"),
        };
        (why, wanted)
    });
    kit::row(ui, "curve", &[3.0, 1.1], |i, ui, height| {
        let curve = edited_curve(setup, fan, gpu);
        if i == 0 {
            kit::card_with(ui, CardStyle::default(), height, |ui| {
                kit::card_header(ui, "Curve", |ui| {
                    kit::legend(
                        ui,
                        &[
                            (Swatch::Line(CYAN), "Fan speed"),
                            (Swatch::Dashed(CPU), "CPU now"),
                            (Swatch::Dashed(GPU), "GPU now"),
                        ],
                    );
                });
                editor(ui, curve, temps);
                ui.label(small(
                    format!(
                        "Drag a point, or type values. Speed never falls as temperature rises, and slows only after a {HYSTERESIS_C} °C drop."
                    ),
                    MUTED,
                ));
            });
        } else {
            kit::card_with(ui, CardStyle::default(), height, |ui| {
                ui.label(h2("Points"));
                points_table(ui, curve);
                if let Some((why, wanted)) = &now_line {
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                        kit::note(ui, CYAN_DIM, alpha(CYAN, 0x55), |ui| {
                            let mut job = egui::text::LayoutJob::default();
                            let f = |c| egui::TextFormat {
                                font_id: text_font(13.0),
                                color: c,
                                ..Default::default()
                            };
                            job.append(
                                "Now: ",
                                0.0,
                                egui::TextFormat {
                                    font_id: semibold(13.0),
                                    color: CYAN,
                                    ..Default::default()
                                },
                            );
                            job.append(&format!("{why}, so the fans run at "), 0.0, f(TEXT_SOFT));
                            job.append(
                                &format!("{wanted}%"),
                                0.0,
                                egui::TextFormat {
                                    font_id: semibold(13.0),
                                    color: TEXT,
                                    ..Default::default()
                                },
                            );
                            ui.add(egui::Label::new(job).wrap());
                        });
                    });
                }
            });
        }
    });
}

/// Temperatures the editor shows.
const T_MIN: f32 = 20.0;
const T_MAX: f32 = 100.0;

fn editor(ui: &mut Ui, curve: &mut Curve, temps: Option<(u8, u8)>) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 320.0), Sense::hover());
    let area = Rect::from_min_max(rect.min + vec2(42.0, 8.0), rect.max - vec2(8.0, 24.0));
    let x = |t: f32| area.left() + (t - T_MIN) / (T_MAX - T_MIN) * area.width();
    let y = |p: f32| area.bottom() - p / 100.0 * area.height();
    let painter = ui.painter_at(rect.expand(4.0));
    let label = text_font(11.0);

    // Zones the curve cannot enter: below the minimum, and the full-speed end.
    let min_y = y(f32::from(MIN_PERCENT));
    painter.rect_filled(Rect::from_min_max(pos2(area.left(), min_y), area.max), 0.0, alpha(RED, 0x10));
    painter.text(
        pos2(area.left() + 8.0, min_y + 6.0),
        Align2::LEFT_TOP,
        format!("Minimum {MIN_PERCENT}% while a curve is active"),
        label.clone(),
        MUTED,
    );
    let full = x(f32::from(FULL_FROM_C));
    painter.rect_filled(Rect::from_min_max(pos2(full, area.top()), area.max), 0.0, alpha(RED, 0x18));
    painter.line_segment(
        [pos2(full, area.top()), pos2(full, area.bottom())],
        Stroke::new(1.0, alpha(RED, 0x88)),
    );
    painter.text(
        pos2(full + 6.0, area.top() + 6.0),
        Align2::LEFT_TOP,
        format!("Full speed\nfrom {FULL_FROM_C} °C"),
        label.clone(),
        RED_LABEL,
    );

    // Grid and scales.
    for t in (30..=100).step_by(10) {
        let tx = x(t as f32);
        painter.line_segment([pos2(tx, area.top()), pos2(tx, area.bottom())], Stroke::new(1.0, BORDER));
        let text = if t == 100 { "100 °C".to_string() } else { format!("{t}") };
        let align = if t == 100 { Align2::RIGHT_TOP } else { Align2::CENTER_TOP };
        painter.text(pos2(tx, area.bottom() + 6.0), align, text, label.clone(), MUTED);
    }
    for p in (0..=100).step_by(25) {
        let py = y(p as f32);
        painter.line_segment([pos2(area.left(), py), pos2(area.right(), py)], Stroke::new(1.0, BORDER));
        painter.text(
            pos2(area.left() - 8.0, py),
            Align2::RIGHT_CENTER,
            format!("{p}%"),
            label.clone(),
            MUTED,
        );
    }

    // Live temperatures.
    if let Some((cpu, gpu)) = temps {
        for (t, colour, name) in [(gpu, GPU, "GPU"), (cpu, CPU, "CPU")] {
            let tx = x(f32::from(t).clamp(T_MIN, T_MAX));
            painter.add(Shape::dashed_line(
                &[pos2(tx, area.top()), pos2(tx, area.bottom())],
                Stroke::new(1.5, alpha(colour, 0xCC)),
                5.0,
                4.0,
            ));
            painter.text(
                pos2(tx + 4.0, area.bottom() - 6.0),
                Align2::LEFT_BOTTOM,
                format!("{name} {t}"),
                label.clone(),
                colour,
            );
        }
    }

    // The curve as the firmware runs it: steps, with the safety tail.
    let mut line = Vec::new();
    let mut last: Option<u8> = None;
    for t in T_MIN as u8..=T_MAX as u8 {
        let p = curve.percent_at(t);
        if let Some(lp) = last
            && lp != p
        {
            line.push(pos2(x(f32::from(t)), y(f32::from(lp))));
        }
        line.push(pos2(x(f32::from(t)), y(f32::from(p))));
        last = Some(p);
    }
    painter.add(Shape::line(line.clone(), Stroke::new(6.0, alpha(CYAN, 0x30))));
    painter.add(Shape::line(line, Stroke::new(2.5, CYAN)));

    // Draggable points.
    let n = curve.0.len();
    let mut tip: Option<(Pos2, String)> = None;
    for i in 0..n {
        let Point(t, p) = curve.0[i];
        let centre = pos2(x(f32::from(t)), y(f32::from(p)));
        let id = ui.scope_id().with(("curve_point", i));
        let r = ui.interact(Rect::from_center_size(centre, Vec2::splat(22.0)), id, Sense::drag());
        if r.dragged()
            && let Some(pos) = r.interact_pointer_pos()
        {
            let lo = if i == 0 { *POINT_TEMPS_C.start() } else { curve.0[i - 1].0 + 1 };
            let hi = if i + 1 == n { *POINT_TEMPS_C.end() } else { curve.0[i + 1].0 - 1 };
            let nt = (T_MIN + (pos.x - area.left()) / area.width() * (T_MAX - T_MIN))
                .round()
                .clamp(f32::from(lo), f32::from(hi)) as u8;
            let np = ((area.bottom() - pos.y) / area.height() * 100.0)
                .round()
                .clamp(f32::from(MIN_PERCENT), 100.0) as u8;
            set_point(curve, i, nt, np);
        }
        let Point(t, p) = curve.0[i];
        let centre = pos2(x(f32::from(t)), y(f32::from(p)));
        let hot = r.hovered() || r.dragged();
        if hot {
            painter.circle_filled(centre, 12.0, alpha(CYAN, 0x33));
            tip = Some((centre, format!("{t} °C · {p}%")));
            ui.ctx().set_cursor_icon(if r.dragged() { CursorIcon::Grabbing } else { CursorIcon::Grab });
        }
        painter.circle(centre, 7.0, if hot { CYAN } else { CARD }, Stroke::new(2.5, CYAN));
    }
    if let Some((at, text)) = tip {
        let galley = painter.layout_no_wrap(text, semibold(12.0), TEXT);
        let r = Rect::from_min_size(at + vec2(12.0, -34.0), galley.size() + vec2(14.0, 10.0));
        painter.rect(r, 6.0, PANEL, Stroke::new(1.0, BORDER_STRONG), StrokeKind::Inside);
        painter.galley(r.min + vec2(7.0, 5.0), galley, TEXT);
    }
}

/// Moves point `i`, keeping speeds from falling as temperature rises: points after it are raised
/// and points before it lowered as needed.
fn set_point(curve: &mut Curve, i: usize, t: u8, p: u8) {
    curve.0[i] = Point(t, p);
    for q in &mut curve.0[i + 1..] {
        q.1 = q.1.max(p);
    }
    for q in &mut curve.0[..i] {
        q.1 = q.1.min(p);
    }
}

fn points_table(ui: &mut Ui, curve: &mut Curve) {
    let n = curve.0.len();
    let mut remove = None;
    egui::Grid::new("points").num_columns(4).spacing([10.0, 8.0]).show(ui, |ui| {
        ui.label(tiny("#", MUTED));
        ui.label(tiny("TEMPERATURE", MUTED));
        ui.label(tiny("FAN SPEED", MUTED));
        ui.label("");
        ui.end_row();
        for i in 0..n {
            let lo = if i == 0 { *POINT_TEMPS_C.start() } else { curve.0[i - 1].0 + 1 };
            let hi = if i + 1 == n { *POINT_TEMPS_C.end() } else { curve.0[i + 1].0.saturating_sub(1) };
            let Point(mut t, mut p) = curve.0[i];
            ui.label(small(format!("{}", i + 1), MUTED));
            let a =
                ui.add_sized([78.0, 38.0], egui::DragValue::new(&mut t).range(lo..=hi.max(lo)).suffix(" °C"));
            let b =
                ui.add_sized([70.0, 38.0], egui::DragValue::new(&mut p).range(MIN_PERCENT..=100).suffix("%"));
            if a.changed() || b.changed() {
                set_point(curve, i, t, p);
            }
            let (r, resp) = ui
                .allocate_exact_size(Vec2::splat(28.0), if n > 1 { Sense::click() } else { Sense::hover() });
            if n > 1 {
                let resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Remove this point");
                if resp.hovered() {
                    ui.painter().rect_filled(r, 6.0, HOVER);
                }
                icons::draw(
                    ui.painter(),
                    r.shrink(9.0),
                    Icon::Close,
                    if resp.hovered() { RED_TEXT } else { MUTED },
                    1.5,
                );
                if resp.clicked() {
                    remove = Some(i);
                }
            }
            ui.end_row();
        }
    });
    if let Some(i) = remove {
        curve.0.remove(i);
    }
    let room = curve.0.last().is_some_and(|l| l.0 < *POINT_TEMPS_C.end());
    if kit::small_button(ui, "Add point", n < MAX_POINTS && room).clicked()
        && let Some(&Point(t, p)) = curve.0.last()
    {
        curve.0.push(Point((t + 5).min(*POINT_TEMPS_C.end()), p));
    }
    ui.label(tiny(
        format!("Up to {MAX_POINTS} points, {}-{} °C.", POINT_TEMPS_C.start(), POINT_TEMPS_C.end()),
        MUTED,
    ));
}

fn target_cards(ui: &mut Ui, targets: &mut Targets, s: &Shared) {
    let status = s.status.as_ref();
    let reading = status.and_then(|st| st.reading);
    let live = status.and_then(|st| st.fans.targets);
    kit::row(ui, "targets", &[1.0, 1.0], |i, ui, height| {
        let (name, now, colour) =
            [("CPU", reading.map(|r| r.cpu_c), CPU), ("GPU", reading.map(|r| r.gpu_c), GPU)][i];
        let target = if i == 0 { &mut targets.cpu_c } else { &mut targets.gpu_c };
        let unreachable = live.is_some_and(|l| l[i].unreachable);
        let above = now.is_some_and(|n| n > *target);
        let style =
            if above || unreachable { CardStyle::tinted(alpha(ORANGE, 0x66)) } else { CardStyle::default() };
        kit::card_with(ui, style, height, |ui| {
            ui.horizontal(|ui| {
                ui.label(h2(&format!("{name} target")));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(format!("{target} °C")).font(display(32.0)).color(colour));
                });
            });
            kit::labelled_slider(
                ui,
                &format!("Target, {} to {} °C", TARGETS_C.start(), TARGETS_C.end()),
                target,
                *TARGETS_C.start(),
                *TARGETS_C.end(),
                colour,
            );
            if let Some(now) = now {
                let diff = i16::from(now) - i16::from(*target);
                let mut text = match diff {
                    d if d > 0 => format!("Now {now} °C, {d} °C above target"),
                    0 => format!("Now {now} °C, at target"),
                    d => format!("Now {now} °C, {} °C below target", -d),
                };
                if let Some(c) = live.map(|l| l[i]) {
                    if c.unreachable {
                        text = format!("{name} above target, fans at maximum");
                    } else if c.trend_c_s > 0.05 && diff > -3 {
                        text.push_str(": fans rising");
                    }
                }
                if above || unreachable {
                    kit::note(ui, ORANGE_DIM, alpha(ORANGE, 0x66), |ui| {
                        kit::icon_line(ui, Icon::ArrowUp, ORANGE, small(text, ORANGE_SOFT));
                    });
                } else {
                    kit::note(ui, CARD, BORDER, |ui| {
                        kit::icon_line(ui, Icon::Check, CYAN, small(text, TEXT_SOFT));
                    });
                }
            }
        });
    });
    kit::row(ui, "target_graph", &[3.0, 1.1], |i, ui, height| {
        if i == 0 {
            kit::card_with(ui, CardStyle::default(), height, |ui| {
                kit::card_header(ui, "Last 10 minutes", |ui| {
                    kit::legend(
                        ui,
                        &[
                            (Swatch::Line(CPU), "CPU °C"),
                            (Swatch::Line(GPU), "GPU °C"),
                            (Swatch::Block(alpha(TEXT, 0x33)), "Fan %"),
                        ],
                    );
                });
                graph::history(
                    ui,
                    &s.history,
                    10,
                    Some([targets.cpu_c, targets.gpu_c]),
                    FanStyle::Area,
                    220.0,
                );
            });
        } else {
            kit::card_with(ui, CardStyle::default(), height, |ui| {
                ui.label(h2("Fans now"));
                let fans = reading.map(|r| r.fan_percent[0].max(r.fan_percent[1]));
                let mut job = egui::text::LayoutJob::default();
                job.append(
                    &fans.map_or("--".into(), |f| f.to_string()),
                    0.0,
                    egui::TextFormat { font_id: display(40.0), color: TEXT, ..Default::default() },
                );
                job.append(
                    " %",
                    0.0,
                    egui::TextFormat {
                        font_id: display(20.0),
                        color: MUTED,
                        valign: egui::Align::BOTTOM,
                        ..Default::default()
                    },
                );
                ui.label(job);
                kit::bar(ui, f32::from(fans.unwrap_or(0)) / 100.0, CYAN);
                if let (Some(_), Some([c, g])) = (reading, live) {
                    let by = if c.demand >= g.demand { "CPU" } else { "GPU" };
                    ui.label(small(
                        format!("Set by the {by}, the chip furthest above its target."),
                        TEXT_SOFT,
                    ));
                }
                ui.label(small(
                    format!(
                        "If a target can't be held, fans run at 100% and you'll see \"GPU above target, fans at maximum\". Fans slow only once a chip is {HYSTERESIS_C} °C under its target."
                    ),
                    MUTED,
                ));
            });
        }
    });
}
