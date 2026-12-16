//! The design's line icons, drawn from their SVG paths so they look as designed at any size.
//! Only the path commands the icons use are read: M L H V C S A Z, absolute and relative.

use eframe::egui::{Color32, Painter, Pos2, Rect, Stroke, Vec2, pos2, vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// The app's fan.
    Logo,
    Dashboard,
    Curves,
    Keyboard,
    Shield,
    Check,
    Lock,
    ArrowUp,
    Plus,
    Minimise,
    Maximise,
    Close,
}

enum Part {
    Path(&'static str),
    /// x, y, width, height, corner radius.
    Rect(f32, f32, f32, f32, f32),
    /// Centre x, centre y, radius.
    Circle(f32, f32, f32),
}

fn parts(icon: Icon) -> (f32, &'static [Part]) {
    use Part::*;
    match icon {
        Icon::Logo => (
            24.0,
            &[
                Circle(12.0, 12.0, 2.5),
                Path(
                    "M12 9.5C12 5 9 3 7 4s-1 5 5 5.5M14.5 12c4.5 0 6.5 3 5.5 5s-5 1-5.5-5M9.5 12c-4.5 0-6.5-3-5.5-5",
                ),
                Path("M12 14.5c0 4.5 3 6.5 5 5.5"),
            ],
        ),
        Icon::Dashboard => (24.0, &[Path("M4 13a8 8 0 1 1 16 0"), Path("M12 13l4-4"), Path("M4 17h16")]),
        Icon::Curves => (24.0, &[Path("M3 20h18M3 20V4"), Path("M6 17c4 0 5-3 7-6s4-5 7-5")]),
        Icon::Keyboard => (
            24.0,
            &[Rect(2.0, 6.0, 20.0, 12.0, 2.0), Path("M6 10h.01M10 10h.01M14 10h.01M18 10h.01M7 14h10")],
        ),
        Icon::Shield => (24.0, &[Path("M12 3 4 6v6c0 5 3.5 8 8 9 4.5-1 8-4 8-9V6z"), Path("m9 12 2 2 4-4")]),
        Icon::Check => (24.0, &[Path("m5 12 5 5 9-10")]),
        Icon::Lock => (24.0, &[Rect(5.0, 11.0, 14.0, 10.0, 2.0), Path("M8 11V7a4 4 0 0 1 8 0v4")]),
        Icon::ArrowUp => (24.0, &[Path("M12 19V5M5 12l7-7 7 7")]),
        Icon::Plus => (14.0, &[Path("M7 1v12M1 7h12")]),
        Icon::Minimise => (12.0, &[Path("M1 6h10")]),
        Icon::Maximise => (12.0, &[Rect(1.5, 1.5, 9.0, 9.0, 0.0)]),
        Icon::Close => (12.0, &[Path("M1 1l10 10M11 1 1 11")]),
    }
}

/// Draws `icon` to fill `rect`, with lines `width` wide in the icon's own units (the design uses
/// 2 for 24-unit icons).
pub fn draw(painter: &Painter, rect: Rect, icon: Icon, colour: Color32, width: f32) {
    let (units, parts) = parts(icon);
    let scale = rect.width().min(rect.height()) / units;
    let origin = rect.center() - Vec2::splat(units * scale / 2.0);
    let at = |p: Pos2| origin + p.to_vec2() * scale;
    let stroke = Stroke::new(width * scale, colour);
    for part in parts {
        match *part {
            Part::Path(d) => {
                for line in flatten(d) {
                    let pts: Vec<Pos2> = line.into_iter().map(at).collect();
                    if pts.len() == 2 && pts[0].distance(pts[1]) < 0.6 * scale {
                        // A dot, as the keyboard's keys ("h.01").
                        painter.circle_filled(pts[0], stroke.width / 2.0, colour);
                    } else {
                        painter.line(pts, stroke);
                    }
                }
            }
            Part::Rect(x, y, w, h, r) => {
                let rect = Rect::from_min_size(at(pos2(x, y)), vec2(w, h) * scale);
                painter.rect_stroke(rect, r * scale, stroke, eframe::egui::StrokeKind::Middle);
            }
            Part::Circle(x, y, r) => {
                painter.circle_stroke(at(pos2(x, y)), r * scale, stroke);
            }
        }
    }
}

/// An SVG path as polylines, curves flattened.
fn flatten(d: &str) -> Vec<Vec<Pos2>> {
    let mut lines: Vec<Vec<Pos2>> = Vec::new();
    let mut nums = Numbers::new(d);
    let (mut cur, mut start) = (Pos2::ZERO, Pos2::ZERO);
    // The last cubic's second control point, for S.
    let mut last_ctrl: Option<Pos2> = None;
    let mut cmd = 'M';
    while let Some(c) = nums.command().or(nums.more().then_some(cmd)) {
        let rel = c.is_ascii_lowercase();
        let base = if rel { cur.to_vec2() } else { Vec2::ZERO };
        let mut ctrl = None;
        match c.to_ascii_uppercase() {
            'M' => {
                let p = nums.point() + base;
                lines.push(vec![p]);
                cur = p;
                start = p;
                // Further pairs after a move are lines.
                cmd = if rel { 'l' } else { 'L' };
                continue;
            }
            'L' => {
                cur = nums.point() + base;
                push(&mut lines, cur);
            }
            'H' => {
                let x = nums.num() + if rel { cur.x } else { 0.0 };
                cur = pos2(x, cur.y);
                push(&mut lines, cur);
            }
            'V' => {
                let y = nums.num() + if rel { cur.y } else { 0.0 };
                cur = pos2(cur.x, y);
                push(&mut lines, cur);
            }
            'C' | 'S' => {
                let c1 = if c.eq_ignore_ascii_case(&'C') {
                    nums.point() + base
                } else {
                    last_ctrl.map_or(cur, |l| cur + (cur - l))
                };
                let c2 = nums.point() + base;
                let end = nums.point() + base;
                for i in 1..=12 {
                    let t = i as f32 / 12.0;
                    let u = 1.0 - t;
                    let p = cur.to_vec2() * u * u * u
                        + c1.to_vec2() * 3.0 * u * u * t
                        + c2.to_vec2() * 3.0 * u * t * t
                        + end.to_vec2() * t * t * t;
                    push(&mut lines, p.to_pos2());
                }
                ctrl = Some(c2);
                cur = end;
            }
            'A' => {
                let (rx, ry) = (nums.num(), nums.num());
                let _rotation = nums.num();
                let (large, sweep) = (nums.num() != 0.0, nums.num() != 0.0);
                let end = nums.point() + base;
                for p in arc(cur, end, rx.max(ry), large, sweep) {
                    push(&mut lines, p);
                }
                cur = end;
            }
            'Z' => {
                cur = start;
                push(&mut lines, cur);
            }
            _ => break,
        }
        last_ctrl = ctrl;
        cmd = c;
    }
    lines
}

fn push(lines: &mut Vec<Vec<Pos2>>, p: Pos2) {
    match lines.last_mut() {
        Some(l) => l.push(p),
        None => lines.push(vec![p]),
    }
}

/// A circular arc from `a` to `b` (the icons' arcs are all circles, unrotated).
fn arc(a: Pos2, b: Pos2, r: f32, large: bool, sweep: bool) -> Vec<Pos2> {
    let mid = a + (b - a) / 2.0;
    let half = (b - a).length() / 2.0;
    let r = r.max(half);
    let h = (r * r - half * half).max(0.0).sqrt();
    let n = (b - a).normalized().rot90();
    let centre = if large != sweep { mid + n * h } else { mid - n * h };
    let start = (a - centre).angle();
    let mut span = (b - centre).angle() - start;
    if sweep && span < 0.0 {
        span += std::f32::consts::TAU;
    } else if !sweep && span > 0.0 {
        span -= std::f32::consts::TAU;
    }
    (1..=24)
        .map(|i| {
            let t = start + span * i as f32 / 24.0;
            centre + vec2(t.cos(), t.sin()) * r
        })
        .collect()
}

/// Reads an SVG path's commands and numbers ("M12 3 4 6v6c0 5 3.5 8 8 9").
struct Numbers<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Numbers<'a> {
    fn new(s: &'a str) -> Self {
        Numbers { s: s.as_bytes(), i: 0 }
    }
    fn skip(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b',') {
            self.i += 1;
        }
    }
    fn command(&mut self) -> Option<char> {
        self.skip();
        let c = *self.s.get(self.i)?;
        if c.is_ascii_alphabetic() {
            self.i += 1;
            Some(c as char)
        } else {
            None
        }
    }
    fn more(&mut self) -> bool {
        self.skip();
        self.s.get(self.i).is_some_and(|c| c.is_ascii_digit() || matches!(c, b'-' | b'.'))
    }
    fn num(&mut self) -> f32 {
        self.skip();
        let begin = self.i;
        let mut seen_dot = false;
        if self.s.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        while let Some(&c) = self.s.get(self.i) {
            if c.is_ascii_digit() {
                self.i += 1;
            } else if c == b'.' && !seen_dot {
                seen_dot = true;
                self.i += 1;
            } else {
                break;
            }
        }
        std::str::from_utf8(&self.s[begin..self.i]).ok().and_then(|t| t.parse().ok()).unwrap_or(0.0)
    }
    fn point(&mut self) -> Pos2 {
        pos2(self.num(), self.num())
    }
}
