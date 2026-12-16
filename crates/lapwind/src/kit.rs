//! The design's controls, drawn to its measurements: cards, chips, segmented switches, buttons,
//! tick boxes, sliders, bars, swatches and key caps. egui's own widgets are used only for text
//! entry, number boxes and drop-downs.

use eframe::egui::{
    self, Color32, CornerRadius, CursorIcon, Frame, Id, Margin, Rect, Response, RichText, Sense, Shadow,
    Stroke, StrokeKind, Ui, Vec2, WidgetText, pos2, vec2,
};

use crate::{
    icons::{self, Icon},
    theme::{self, *},
};

/// Space between cards, as in the design.
pub const GAP: f32 = 14.0;

/// Card look: fill, border and inner margin.
#[derive(Clone, Copy)]
pub struct CardStyle {
    pub fill: Color32,
    pub border: Color32,
    pub margin: Margin,
    pub radius: u8,
}

impl Default for CardStyle {
    fn default() -> Self {
        CardStyle { fill: CARD, border: BORDER, margin: Margin::symmetric(20, 18), radius: 10 }
    }
}

impl CardStyle {
    pub fn tinted(border: Color32) -> Self {
        CardStyle { border, ..Self::default() }
    }
    pub fn margin(mut self, x: i8, y: i8) -> Self {
        self.margin = Margin::symmetric(x, y);
        self
    }
}

/// A card filling the width it is given, at least `min_height` tall.
pub fn card_with<R>(ui: &mut Ui, style: CardStyle, min_height: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(style.fill)
        .stroke(Stroke::new(1.0, style.border))
        .corner_radius(CornerRadius::same(style.radius))
        .inner_margin(style.margin)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let inner_min = min_height - f32::from(style.margin.top + style.margin.bottom) - 2.0;
            ui.set_min_height(inner_min.max(0.0));
            ui.spacing_mut().item_spacing.y = 12.0;
            add(ui)
        })
        .inner
}

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    card_with(ui, CardStyle::default(), 0.0, add)
}

/// Lays out cards side by side with widths in proportion to `weights`, all as tall as the
/// tallest (measured on the previous frame).
pub fn row(ui: &mut Ui, id: &str, weights: &[f32], mut add: impl FnMut(usize, &mut Ui, f32)) {
    let id = Id::unique(("lapwind_row", id));
    let height: f32 = ui.ctx().data(|d| d.get_temp(id)).unwrap_or(0.0);
    let total: f32 = weights.iter().sum();
    let width = ui.available_width() - GAP * (weights.len() as f32 - 1.0);
    let mut tallest: f32 = 0.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        for (i, w) in weights.iter().enumerate() {
            let size = vec2(width * w / total, 0.0);
            let r = ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(size.x);
                add(i, ui, height);
            });
            tallest = tallest.max(r.response.rect.height());
        }
    });
    if (tallest - height).abs() > 0.5 {
        ui.ctx().data_mut(|d| d.insert_temp(id, tallest));
        ui.ctx().request_repaint();
    }
}

/// A card title row: the title on the left, `right` drawn from the right edge.
pub fn card_header(ui: &mut Ui, title: &str, right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.label(theme::h2(title));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right);
    });
}

/// The page title and its subtitle, with `right` (a switch or a button) at the right.
pub fn page_header(ui: &mut Ui, title: &str, subtitle: &str, right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(theme::h1(title));
            ui.label(theme::muted(subtitle));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Max), right);
    });
}

fn hovered_fill(resp: &Response, normal: Color32, hover: Color32) -> Color32 {
    if resp.hovered() { hover } else { normal }
}

/// A pill-shaped choice, 36 px high.
pub fn chip(ui: &mut Ui, text: &str, selected: bool) -> Response {
    let font = if selected { semibold(14.0) } else { text_font(14.0) };
    let colour = if selected { TEXT } else { TEXT_2 };
    let galley = ui.painter().layout_no_wrap(text.into(), font, colour);
    let size = vec2(galley.size().x + 28.0, 36.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let (fill, border) = if selected {
        (CYAN_DIM, CYAN)
    } else {
        (
            hovered_fill(&resp, Color32::TRANSPARENT, HOVER),
            if resp.hovered() { DASHED } else { BORDER_STRONG },
        )
    };
    let p = ui.painter();
    p.rect(rect, 18.0, fill, Stroke::new(1.0, border), StrokeKind::Inside);
    p.galley(rect.center() - galley.size() / 2.0, galley, colour);
    resp
}

/// The design's segmented switch (the mode to edit). Returns the index clicked.
pub fn segmented(ui: &mut Ui, labels: &[&str], selected: usize, accent: Color32) -> Option<usize> {
    let font = display(15.0);
    let galleys: Vec<_> = labels
        .iter()
        .map(|l| {
            let job = RichText::new(l.to_uppercase()).font(font.clone()).extra_letter_spacing(0.9);
            WidgetText::from(job).into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                font.clone(),
            )
        })
        .collect();
    let widths: Vec<f32> = galleys.iter().map(|g| g.size().x + 44.0).collect();
    let size = vec2(widths.iter().sum::<f32>() + 8.0, 48.0);
    let (outer, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(outer, 10.0, CARD, Stroke::new(1.0, BORDER), StrokeKind::Inside);
    let mut x = outer.left() + 4.0;
    let mut clicked = None;
    for (i, (g, w)) in galleys.into_iter().zip(widths).enumerate() {
        let r = Rect::from_min_size(pos2(x, outer.top() + 4.0), vec2(w, 40.0));
        x += w;
        let resp = ui.interact(r, ui.scope_id().with(("seg", labels[i])), Sense::click());
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        let on = i == selected;
        if on {
            ui.painter().rect_filled(r, 7.0, accent);
        } else if resp.hovered() {
            ui.painter().rect_filled(r, 7.0, HOVER);
        }
        let colour = if on { on_colour(accent) } else { TEXT_2 };
        ui.painter().galley(r.center() - g.size() / 2.0, g, colour);
        if resp.clicked() {
            clicked = Some(i);
        }
    }
    clicked
}

/// Dark text on a bright accent fill.
pub fn on_colour(accent: Color32) -> Color32 {
    if accent == ORANGE {
        Color32::from_rgb(0x2A, 0x14, 0x05)
    } else if accent == RED {
        Color32::from_rgb(0x2A, 0x08, 0x0D)
    } else {
        ON_CYAN
    }
}

/// The main action: cyan fill, capitals, a glow. When disabled it stays readable but flat.
pub fn primary(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let job = RichText::new(text.to_uppercase()).font(display(16.0)).extra_letter_spacing(1.0);
    let galley =
        WidgetText::from(job).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, display(16.0));
    let size = vec2(galley.size().x + 48.0, 46.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let p = ui.painter();
    if enabled {
        let resp_hover = resp.hovered();
        p.add(Shadow { offset: [0, 0], blur: 22, spread: 0, color: alpha(CYAN, 0x55) }.as_shape(rect, 8));
        p.rect_filled(rect, 8.0, if resp_hover { CYAN_HOVER } else { CYAN });
        p.galley(rect.center() - galley.size() / 2.0, galley, ON_CYAN);
    } else {
        p.rect(rect, 8.0, RAISED, Stroke::new(1.0, BORDER_STRONG), StrokeKind::Inside);
        p.galley(rect.center() - galley.size() / 2.0, galley, DISABLED);
    }
    if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

/// A plain button: dark fill, border, semibold text. `height` is 44 or 46 in the design.
pub fn secondary(ui: &mut Ui, text: &str, enabled: bool, height: f32) -> Response {
    button(ui, text, enabled, height, CARD, BORDER_STRONG, TEXT)
}

/// A red-outlined button, as the design's reset.
pub fn danger(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    button(ui, text, enabled, 44.0, Color32::TRANSPARENT, RED, RED_TEXT)
}

/// A small outlined button (36 px), as "Change".
pub fn small_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let font = text_font(14.0);
    let colour = if enabled { TEXT } else { DISABLED };
    let galley = ui.painter().layout_no_wrap(text.into(), font, colour);
    let (rect, resp) = ui.allocate_exact_size(
        vec2(galley.size().x + 28.0, 36.0),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let fill = if enabled && resp.hovered() { HOVER } else { Color32::TRANSPARENT };
    ui.painter().rect(rect, 6.0, fill, Stroke::new(1.0, BORDER_STRONG), StrokeKind::Inside);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, colour);
    if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

fn button(
    ui: &mut Ui,
    text: &str,
    enabled: bool,
    height: f32,
    fill: Color32,
    border: Color32,
    colour: Color32,
) -> Response {
    let font = semibold(14.0);
    let colour = if enabled { colour } else { DISABLED };
    let galley = ui.painter().layout_no_wrap(text.into(), font, colour);
    let size = vec2(galley.size().x + 36.0, height);
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let fill = if enabled && resp.hovered() { HOVER } else { fill };
    let border = if enabled { border } else { BORDER };
    ui.painter().rect(rect, 8.0, fill, Stroke::new(1.0, border), StrokeKind::Inside);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, colour);
    if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

/// A tick box with its label, 36 px high, cyan when ticked. Returns true when changed.
pub fn checkbox(ui: &mut Ui, value: &mut bool, text: &str) -> bool {
    checkbox_enabled(ui, value, text, true)
}

pub fn checkbox_enabled(ui: &mut Ui, value: &mut bool, text: &str, enabled: bool) -> bool {
    let colour = if enabled { TEXT_SOFT } else { DISABLED };
    let wrap = ui.available_width() - 28.0;
    let galley = ui.painter().layout(text.into(), text_font(14.0), colour, wrap.max(40.0));
    let size = vec2(18.0 + 10.0 + galley.size().x, galley.size().y.max(28.0));
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let resp = if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp };
    let boxr = Rect::from_center_size(pos2(rect.left() + 9.0, rect.center().y), Vec2::splat(18.0));
    let p = ui.painter();
    if *value {
        p.rect_filled(boxr, 3.0, if enabled { CYAN } else { BORDER_STRONG });
        icons::draw(p, boxr.shrink(2.0), Icon::Check, ON_CYAN, 3.4);
    } else {
        let border = if enabled && resp.hovered() { CYAN } else { DASHED };
        p.rect(boxr, 3.0, PANEL, Stroke::new(1.5, border), StrokeKind::Inside);
    }
    p.galley(pos2(boxr.right() + 10.0, rect.center().y - galley.size().y / 2.0), galley, colour);
    if resp.clicked() {
        *value = !*value;
        return true;
    }
    false
}

/// The design's range slider: a 6 px track filled in `accent` up to a round knob. Returns true
/// when the value changed.
pub fn slider(ui: &mut Ui, value: &mut u8, min: u8, max: u8, accent: Color32) -> bool {
    let width = ui.available_width().max(120.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click_and_drag());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let track = Rect::from_min_max(
        pos2(rect.left() + 8.0, rect.center().y - 3.0),
        pos2(rect.right() - 8.0, rect.center().y + 3.0),
    );
    let mut changed = false;
    if let Some(p) = resp.interact_pointer_pos()
        && (resp.dragged() || resp.clicked())
    {
        let t = ((p.x - track.left()) / track.width()).clamp(0.0, 1.0);
        let v = (f32::from(min) + t * f32::from(max - min)).round() as u8;
        if v != *value {
            *value = v;
            changed = true;
        }
    }
    if resp.has_focus() {
        let (left, right) =
            ui.input(|i| (i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight)));
        if left && *value > min {
            *value -= 1;
            changed = true;
        }
        if right && *value < max {
            *value += 1;
            changed = true;
        }
    }
    let t = f32::from(value.saturating_sub(min)) / f32::from((max - min).max(1));
    let x = track.left() + t * track.width();
    let p = ui.painter();
    p.rect_filled(track, 3.0, BORDER_STRONG);
    p.rect_filled(Rect::from_min_max(track.min, pos2(x, track.max.y)), 3.0, accent);
    let knob = pos2(x, rect.center().y);
    if resp.hovered() || resp.dragged() {
        p.circle_filled(knob, 12.0, alpha(accent, 0x33));
    }
    p.circle_filled(knob, 8.0, accent);
    p.circle_stroke(knob, 8.0, Stroke::new(2.0, CARD));
    changed
}

/// A slider with its label above, as the design's "Brightness · 75%".
pub fn labelled_slider(ui: &mut Ui, label: &str, value: &mut u8, min: u8, max: u8, accent: Color32) -> bool {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.label(small(label, TEXT_2));
        slider(ui, value, min, max, accent)
    })
    .inner
}

/// A 6 px progress bar, as under the fan speeds.
pub fn bar(ui: &mut Ui, fraction: f32, colour: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    ui.painter().rect_filled(rect, 3.0, BORDER);
    let w = rect.width() * fraction.clamp(0.0, 1.0);
    if w > 0.5 {
        ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(w, 6.0)), 3.0, colour);
    }
}

/// A round colour choice, 36 px, ringed in white when selected.
pub fn swatch(ui: &mut Ui, colour: Color32, selected: bool, label: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(label);
    let c = rect.center();
    ui.painter().circle_filled(c, 17.0, colour);
    if selected {
        ui.painter().circle_stroke(c, 17.0, Stroke::new(2.0, TEXT));
    } else if resp.hovered() {
        ui.painter().circle_stroke(c, 17.0, Stroke::new(2.0, alpha(TEXT, 0x66)));
    }
    resp
}

/// The dashed "custom colour" circle with a plus.
pub fn add_swatch(ui: &mut Ui) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Choose a colour");
    let c = rect.center();
    dashed_circle(ui.painter(), c, 17.0, if resp.hovered() { TEXT_2 } else { DASHED });
    icons::draw(ui.painter(), Rect::from_center_size(c, Vec2::splat(14.0)), Icon::Plus, TEXT_2, 1.8);
    resp
}

fn dashed_circle(p: &egui::Painter, c: egui::Pos2, r: f32, colour: Color32) {
    for i in 0..20 {
        let a0 = i as f32 / 20.0 * std::f32::consts::TAU;
        let a1 = a0 + std::f32::consts::TAU / 40.0;
        p.line_segment(
            [c + vec2(a0.cos(), a0.sin()) * r, c + vec2(a1.cos(), a1.sin()) * r],
            Stroke::new(1.0, colour),
        );
    }
}

/// A key cap, as "Ctrl".
pub fn kbd(ui: &mut Ui, text: &str) {
    let galley = ui.painter().layout_no_wrap(text.into(), text_font(14.0), TEXT);
    let (rect, _) = ui.allocate_exact_size(vec2(galley.size().x + 20.0, 34.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 6.0, BORDER_STRONG);
    let top = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.max.y - 2.0));
    p.rect(top, 6.0, RAISED, Stroke::new(1.0, BORDER_STRONG), StrokeKind::Inside);
    p.galley(top.center() - galley.size() / 2.0, galley, TEXT);
}

/// A line with an icon in front, as the safety list's ticks.
pub fn icon_line(ui: &mut Ui, icon: Icon, colour: Color32, text: impl Into<WidgetText>) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
        icons::draw(ui.painter(), rect, icon, colour, 2.4);
        ui.add(egui::Label::new(text).wrap());
    });
}

/// A small boxed note: dark fill, border, smaller text.
pub fn note<R>(ui: &mut Ui, fill: Color32, border: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Two-column rows of label and value, as the fixed limits.
pub fn facts(ui: &mut Ui, rows: &[(&str, RichText)]) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        for (label, value) in rows {
            let width = ui.available_width();
            let value = WidgetText::from(value.clone()).into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                text_font(13.0),
            );
            let label = ui.painter().layout(
                label.to_string(),
                text_font(13.0),
                TEXT_2,
                (width - value.size().x - 16.0).max(80.0),
            );
            let h = label.size().y.max(value.size().y);
            let (rect, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
            ui.painter().galley(rect.min, label, TEXT_2);
            ui.painter().galley(pos2(rect.right() - value.size().x, rect.top()), value, TEXT);
        }
    });
}

/// A legend entry for a graph: a short line (solid, dashed or a filled block) and a name.
pub enum Swatch {
    Line(Color32),
    Dashed(Color32),
    Block(Color32),
}

pub fn legend(ui: &mut Ui, items: &[(Swatch, &str)]) {
    // Measured first, then drawn left to right in one block, so it sits correctly in a
    // right-to-left row.
    let galleys: Vec<_> = items
        .iter()
        .map(|(_, name)| ui.painter().layout_no_wrap(name.to_string(), text_font(12.0), TEXT_2))
        .collect();
    let width: f32 =
        galleys.iter().map(|g| 14.0 + 6.0 + g.size().x).sum::<f32>() + 16.0 * (items.len() as f32 - 1.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 16.0), Sense::hover());
    let p = ui.painter();
    let y = rect.center().y;
    let mut x = rect.left();
    for ((swatch, _), g) in items.iter().zip(galleys) {
        match swatch {
            Swatch::Line(c) => {
                p.line_segment([pos2(x, y), pos2(x + 14.0, y)], Stroke::new(3.0, *c));
            }
            Swatch::Dashed(c) => {
                for dx in [0.0, 8.0] {
                    p.line_segment([pos2(x + dx, y), pos2(x + dx + 5.0, y)], Stroke::new(2.0, *c));
                }
            }
            Swatch::Block(c) => {
                p.rect_filled(Rect::from_center_size(pos2(x + 7.0, y), vec2(14.0, 8.0)), 0.0, *c);
            }
        }
        x += 20.0;
        let w = g.size().x;
        p.galley(pos2(x, y - g.size().y / 2.0), g, TEXT_2);
        x += w + 16.0;
    }
}
