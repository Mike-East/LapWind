//! The design's history graph: CPU and GPU temperatures and fan speed on one 0-100 scale, the
//! 90 °C full-speed line, and target lines when targets are in use. Hovering shows the values.

use std::collections::VecDeque;

use eframe::egui::{Align2, Color32, Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};
use lapwind_core::protocol::Reading;

use crate::theme::{self, *};

/// How the fan speed is drawn: a dashed line (dashboard) or a shaded area (targets).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FanStyle {
    Dashed,
    Area,
}

pub fn history(
    ui: &mut Ui,
    samples: &VecDeque<Reading>,
    minutes: u64,
    targets: Option<[u8; 2]>,
    fan: FanStyle,
    height: f32,
) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let p = ui.painter_at(rect.expand(2.0));
    let plot = Rect::from_min_max(
        pos2(rect.left() + 34.0, rect.top() + 8.0),
        pos2(rect.right() - 4.0, rect.bottom() - 22.0),
    );

    let now = samples.back().map_or(0, |r| r.time);
    let span = (minutes * 60).max(60) as f32;
    let shown: Vec<&Reading> = samples.iter().filter(|r| now.saturating_sub(r.time) as f32 <= span).collect();
    let lowest = shown.iter().map(|r| r.cpu_c.min(r.gpu_c)).min().unwrap_or(40);
    // 40-100 as designed, lower if a reading needs it.
    let floor = (f32::from(lowest.min(40)) / 10.0).floor() * 10.0;
    let y = |v: f32| plot.bottom() - (v.clamp(floor, 100.0) - floor) / (100.0 - floor) * plot.height();
    let x = |t: u64| plot.right() - (now.saturating_sub(t) as f32 / span) * plot.width();

    let label_font = text_font(11.0);
    let mut v = 100.0;
    while v >= floor {
        p.line_segment([pos2(plot.left(), y(v)), pos2(plot.right(), y(v))], Stroke::new(1.0, BORDER));
        p.text(pos2(rect.left(), y(v)), Align2::LEFT_CENTER, format!("{v:.0}"), label_font.clone(), MUTED);
        v -= 20.0;
    }
    p.text(
        pos2(plot.left(), rect.bottom()),
        Align2::LEFT_BOTTOM,
        format!("{minutes} min ago"),
        label_font.clone(),
        MUTED,
    );
    p.text(pos2(plot.right(), rect.bottom()), Align2::RIGHT_BOTTOM, "now", label_font.clone(), MUTED);

    dashed(&p, pos2(plot.left(), y(90.0)), pos2(plot.right(), y(90.0)), Stroke::new(1.0, RED), 4.0, 4.0);
    p.text(
        pos2(plot.right() - 4.0, y(90.0) - 3.0),
        Align2::RIGHT_BOTTOM,
        "90 °C full speed",
        label_font.clone(),
        RED_LABEL,
    );

    if let Some([cpu, gpu]) = targets {
        for (t, colour, name, align) in
            [(cpu, CPU, "CPU", Align2::LEFT_BOTTOM), (gpu, GPU, "GPU", Align2::RIGHT_TOP)]
        {
            let yy = y(f32::from(t));
            dashed(
                &p,
                pos2(plot.left(), yy),
                pos2(plot.right(), yy),
                Stroke::new(1.5, theme::alpha(colour, 0xCC)),
                6.0,
                5.0,
            );
            let at = if align == Align2::LEFT_BOTTOM {
                pos2(plot.left() + 6.0, yy - 3.0)
            } else {
                pos2(plot.right() - 6.0, yy + 3.0)
            };
            p.text(at, align, format!("{name} target {t}"), label_font.clone(), colour);
        }
    }

    if shown.len() < 2 {
        p.text(plot.center(), Align2::CENTER_CENTER, "Collecting readings…", text_font(13.0), MUTED);
        return;
    }
    let fan_pts: Vec<Pos2> =
        shown.iter().map(|r| pos2(x(r.time), y(f32::from(r.fan_percent[0].max(r.fan_percent[1]))))).collect();
    match fan {
        FanStyle::Area => {
            let mut poly = vec![pos2(fan_pts[0].x, plot.bottom())];
            poly.extend(fan_pts.iter().copied());
            poly.push(pos2(fan_pts[fan_pts.len() - 1].x, plot.bottom()));
            // Convex pieces only: one quad per step keeps the fill correct for any shape.
            for w in poly.windows(2).skip(1).take(fan_pts.len() - 1) {
                let quad = vec![pos2(w[0].x, plot.bottom()), w[0], w[1], pos2(w[1].x, plot.bottom())];
                p.add(Shape::convex_polygon(quad, theme::alpha(TEXT, 0x14), Stroke::NONE));
            }
        }
        FanStyle::Dashed => {
            dashed_path(&p, &fan_pts, Stroke::new(1.5, TEXT), 5.0, 4.0);
        }
    }
    let line = |f: &dyn Fn(&Reading) -> u8, colour: Color32| {
        let pts: Vec<Pos2> = shown.iter().map(|r| pos2(x(r.time), y(f32::from(f(r))))).collect();
        p.add(Shape::line(pts, Stroke::new(2.5, colour)));
    };
    line(&|r| r.gpu_c, GPU);
    line(&|r| r.cpu_c, CPU);

    // The values under the pointer.
    if let Some(h) = resp.hover_pos().filter(|h| plot.contains(*h))
        && let Some(r) = shown.iter().min_by_key(|r| ((x(r.time) - h.x).abs() * 10.0) as i64)
    {
        let xx = x(r.time);
        p.line_segment([pos2(xx, plot.top()), pos2(xx, plot.bottom())], Stroke::new(1.0, DASHED));
        for (v, c) in [(r.cpu_c, CPU), (r.gpu_c, GPU)] {
            p.circle_filled(pos2(xx, y(f32::from(v))), 4.0, c);
        }
        let ago = now.saturating_sub(r.time);
        let when = if ago < 60 { format!("{ago} s ago") } else { format!("{} min ago", ago / 60) };
        let text = format!(
            "{when}\nCPU {} °C · GPU {} °C\nFans {}%",
            r.cpu_c,
            r.gpu_c,
            r.fan_percent[0].max(r.fan_percent[1])
        );
        let galley = p.layout(text, text_font(12.0), TEXT, 220.0);
        let size = galley.size() + vec2(16.0, 12.0);
        let left = if xx + 12.0 + size.x > plot.right() { xx - 12.0 - size.x } else { xx + 12.0 };
        let tip = Rect::from_min_size(pos2(left, plot.top() + 4.0), size);
        p.rect(tip, 6.0, PANEL, Stroke::new(1.0, BORDER_STRONG), eframe::egui::StrokeKind::Inside);
        p.galley(tip.min + vec2(8.0, 6.0), galley, TEXT);
    }
}

fn dashed(p: &eframe::egui::Painter, a: Pos2, b: Pos2, stroke: Stroke, dash: f32, gap: f32) {
    let len = a.distance(b);
    if len < 0.5 {
        return;
    }
    let dir = (b - a) / len;
    let mut t = 0.0;
    while t < len {
        let e = (t + dash).min(len);
        p.line_segment([a + dir * t, a + dir * e], stroke);
        t += dash + gap;
    }
}

/// A dashed polyline whose pattern runs on across its points.
fn dashed_path(p: &eframe::egui::Painter, pts: &[Pos2], stroke: Stroke, dash: f32, gap: f32) {
    let period = dash + gap;
    let mut along = 0.0_f32;
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = a.distance(b);
        if len < 0.01 {
            continue;
        }
        let dir = (b - a) / len;
        let mut t = 0.0;
        while t < len {
            let phase = (along + t) % period;
            if phase < dash {
                let e = (t + dash - phase).min(len);
                p.line_segment([a + dir * t, a + dir * e], stroke);
                t = e;
            } else {
                t += period - phase;
            }
        }
        along += len;
    }
}
