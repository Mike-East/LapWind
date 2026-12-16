//! The window: the design's title bar, navigation and four screens; and the tray menu, shortcut
//! and mode pop-up, which keep working while the window is hidden.

use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, Frame, Margin, Panel, Pos2, Rect, ResizeDirection,
    RichText, Sense, Shadow, Stroke, StrokeKind, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId,
    pos2, vec2,
};
use lapwind_core::{fan::Mode, protocol::Request};

use crate::{
    config::AppConfig,
    curves::CurvesPage,
    dashboard::{self, describe_fans, describe_lighting},
    hotkey::Hotkey,
    icons::{self, Icon},
    kit,
    lighting::LightingPage,
    link::Link,
    settings_page::SettingsPage,
    theme::{self, *},
    tray::{Action, MenuChoice, Tray},
};

/// How long the mode pop-up stays.
const POPUP_FOR: Duration = Duration::from_millis(1800);
/// How long a command's result stays on screen.
const MESSAGE_FOR: Duration = Duration::from_secs(6);
/// Space around the pop-up and tray menu for their glow and shadow.
const HALO: f32 = 24.0;
/// The title bar's height.
const TITLE_H: f32 = 52.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Dashboard,
    Curves,
    Lighting,
    Settings,
}

struct Popup {
    mode: Mode,
    until: Instant,
}

struct TrayMenu {
    /// The click position, in points.
    at: Pos2,
    /// Set once the menu has had focus, so losing it closes the menu.
    focused: bool,
    /// When it opened: the click that opened it is not a click outside it.
    opened: Instant,
}

pub struct LapwindApp {
    link: Link,
    page: Page,
    tray: Option<Tray>,
    tray_problem: Option<String>,
    tray_menu: Option<TrayMenu>,
    hotkey: Hotkey,
    config: AppConfig,
    popup: Option<Popup>,
    visible: bool,
    /// eframe shows the window after its first frame whatever the builder said, so a start in
    /// the tray hides it again on the next frames.
    hide_frames: u8,
    quitting: bool,
    curves: CurvesPage,
    lighting: LightingPage,
    settings: SettingsPage,
}

impl LapwindApp {
    pub fn new(cc: &eframe::CreationContext<'_>, start_hidden: bool, page: Option<&str>) -> LapwindApp {
        let ctx = &cc.egui_ctx;
        theme::apply(ctx);
        let config = AppConfig::load();
        let mut hotkey = Hotkey::new(ctx);
        hotkey.set(&config.hotkey);
        let (tray, tray_problem) = match Tray::new(ctx) {
            Ok(t) => (Some(t), None),
            Err(e) => (None, Some(e)),
        };
        let hidden = start_hidden && tray.is_some();
        LapwindApp {
            link: Link::start(ctx.clone()),
            page: match page {
                Some("curves") => Page::Curves,
                Some("lighting") => Page::Lighting,
                Some("settings") => Page::Settings,
                _ => Page::Dashboard,
            },
            tray,
            tray_problem,
            // `--page menu` and `--page popup` open them at start, for checking their look.
            tray_menu: (page == Some("menu")).then(|| TrayMenu {
                at: pos2(1200.0, 700.0),
                focused: false,
                opened: Instant::now(),
            }),
            hotkey,
            config,
            popup: (page == Some("popup"))
                .then(|| Popup { mode: Mode::Gaming, until: Instant::now() + Duration::from_secs(60) }),
            // Hidden only if there is a tray to bring it back from.
            visible: !hidden,
            hide_frames: if hidden { 3 } else { 0 },
            quitting: false,
            curves: CurvesPage::default(),
            lighting: LightingPage::default(),
            settings: SettingsPage::default(),
        }
    }

    fn show_window(&mut self, ctx: &egui::Context) {
        self.visible = true;
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
    }

    fn hide_window(&mut self, ctx: &egui::Context) {
        if self.tray.is_some() {
            self.visible = false;
            self.lighting.keep_preview(ctx, &self.link, false);
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        } else {
            self.quit(ctx);
        }
    }

    fn quit(&mut self, ctx: &egui::Context) {
        self.quitting = true;
        self.lighting.keep_preview(ctx, &self.link, false);
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    fn choose(&mut self, choice: MenuChoice, ctx: &egui::Context) {
        match choice {
            MenuChoice::Mode(m) => self.link.send(Request::SetMode { mode: m }),
            MenuChoice::Open => self.show_window(ctx),
            MenuChoice::Reset => self.link.send(Request::Reset),
            MenuChoice::Quit => self.quit(ctx),
        }
    }

    // ---- Title bar ------------------------------------------------------------------------

    fn title_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let bar = ui.max_rect();
        // Dragging the bar moves the window; a double click maximises. Added first, so the
        // buttons drawn on top of it take their own clicks.
        let drag = ui.interact(bar, ui.scope_id().with("drag"), Sense::click_and_drag());
        if drag.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        let maximised = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if drag.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximised));
        }

        ui.horizontal_centered(|ui| {
            ui.add_space(4.0);
            let (r, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
            icons::draw(ui.painter(), r, Icon::Logo, CYAN, 2.0);
            ui.add_space(2.0);
            ui.label(RichText::new("LAPWIND").font(display(16.0)).extra_letter_spacing(1.3).color(TEXT));

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if window_button(ui, Icon::Close, true).clicked() {
                    self.hide_window(&ctx);
                }
                if window_button(ui, Icon::Maximise, false).clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximised));
                }
                if window_button(ui, Icon::Minimise, false).clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                }
                ui.add_space(16.0);
                ui.spacing_mut().item_spacing.x = 18.0;
                if !self.config.hotkey.is_empty() {
                    ui.label(small(format!("Hotkey: {}", self.config.hotkey.replace('+', " + ")), MUTED));
                }
                let s = self.link.get();
                if let Some(r) = s.status.as_ref().and_then(|st| st.reading) {
                    ui.label(readings_line(r.cpu_c, r.gpu_c, r.fan_percent[0].max(r.fan_percent[1])));
                }
            });
        });
    }

    /// Lets the borderless window be resized from its edges.
    fn resize_edges(&self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
            return;
        }
        let screen = ctx.content_rect();
        let Some(p) = ctx.pointer_hover_pos() else { return };
        const EDGE: f32 = 5.0;
        let (l, r) = (p.x - screen.left() < EDGE, screen.right() - p.x < EDGE);
        let (t, b) = (p.y - screen.top() < EDGE, screen.bottom() - p.y < EDGE);
        let dir = match (l, r, t, b) {
            (true, _, true, _) => Some((ResizeDirection::NorthWest, CursorIcon::ResizeNorthWest)),
            (_, true, true, _) => Some((ResizeDirection::NorthEast, CursorIcon::ResizeNorthEast)),
            (true, _, _, true) => Some((ResizeDirection::SouthWest, CursorIcon::ResizeSouthWest)),
            (_, true, _, true) => Some((ResizeDirection::SouthEast, CursorIcon::ResizeSouthEast)),
            (true, ..) => Some((ResizeDirection::West, CursorIcon::ResizeWest)),
            (_, true, ..) => Some((ResizeDirection::East, CursorIcon::ResizeEast)),
            (_, _, true, _) => Some((ResizeDirection::North, CursorIcon::ResizeNorth)),
            (.., true) => Some((ResizeDirection::South, CursorIcon::ResizeSouth)),
            _ => None,
        };
        if let Some((dir, cursor)) = dir {
            ctx.set_cursor_icon(cursor);
            if ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
            }
        }
    }

    // ---- Navigation -----------------------------------------------------------------------

    fn nav(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 4.0;
        for (p, label, icon) in [
            (Page::Dashboard, "Dashboard", Icon::Dashboard),
            (Page::Curves, "Fan curves", Icon::Curves),
            (Page::Lighting, "Lighting", Icon::Keyboard),
            (Page::Settings, "Settings and safety", Icon::Shield),
        ] {
            let on = self.page == p;
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            let painter = ui.painter();
            if on {
                painter.rect(rect, 8.0, NAV_ON, Stroke::new(1.0, alpha(CYAN, 0x55)), StrokeKind::Inside);
            } else if resp.hovered() {
                painter.rect_filled(rect, 8.0, HOVER);
            }
            let icon_rect =
                Rect::from_center_size(pos2(rect.left() + 14.0 + 9.0, rect.center().y), Vec2::splat(18.0));
            icons::draw(painter, icon_rect, icon, if on { CYAN } else { TEXT_2 }, 2.0);
            let font = if on { semibold(14.0) } else { text_font(14.0) };
            painter.text(
                pos2(icon_rect.right() + 12.0, rect.center().y),
                Align2::LEFT_CENTER,
                label,
                font,
                if on { TEXT } else { TEXT_2 },
            );
            if resp.clicked() {
                self.page = p;
            }
        }

        // The service card sits at the bottom: its height from the last frame sets the gap above it.
        let id = egui::Id::unique("lapwind_service_card");
        let last: f32 = ui.ctx().data(|d| d.get_temp(id)).unwrap_or(90.0);
        ui.add_space((ui.available_height() - last).max(8.0));
        {
            let s = self.link.get();
            let (title, colour, lines) = match (&s.status, &s.problem) {
                (Some(st), _) => {
                    let mut lines = vec![format!("Version {} · up {}", st.version, uptime(st.uptime_s))];
                    lines.push(if st.fans.active {
                        "Fan tables loaded and read back".into()
                    } else {
                        "Firmware runs the fans".into()
                    });
                    ("Service running", TEXT, lines)
                }
                (None, p) => (
                    "Service not connected",
                    RED_TEXT,
                    vec![p.clone().unwrap_or_else(|| "connecting…".into())],
                ),
            };
            let mut lines = lines;
            if let Some(p) = &self.tray_problem {
                lines.push(p.clone());
            }
            drop(s);
            let top = ui.cursor().top();
            kit::card_with(ui, kit::CardStyle::default().margin(14, 14), 0.0, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.label(RichText::new(title).font(semibold(12.0)).color(colour));
                for l in lines {
                    ui.label(tiny(l, MUTED));
                }
            });
            let height = ui.min_rect().bottom() - top;
            if (height - last).abs() > 0.5 {
                ui.ctx().data_mut(|d| d.insert_temp(id, height));
                ui.ctx().request_repaint();
            }
        }
    }

    // ---- Messages, pop-up and tray menu ---------------------------------------------------

    fn messages(&self, ctx: &egui::Context) {
        let s = self.link.get();
        let recent: Vec<_> = s.messages.iter().filter(|m| m.at.elapsed() < MESSAGE_FOR).collect();
        if recent.is_empty() {
            return;
        }
        egui::Area::new(egui::Id::unique("lapwind_messages"))
            .anchor(Align2::RIGHT_BOTTOM, [-20.0, -20.0])
            .show(ctx, |ui| {
                for m in recent {
                    Frame::new()
                        .fill(PANEL)
                        .stroke(Stroke::new(1.0, if m.error { RED } else { BORDER_STRONG }))
                        .corner_radius(10)
                        .shadow(Shadow {
                            offset: [0, 10],
                            blur: 30,
                            spread: 0,
                            color: alpha(Color32::BLACK, 0x80),
                        })
                        .inner_margin(Margin::symmetric(16, 12))
                        .show(ui, |ui| {
                            ui.set_max_width(380.0);
                            let icon = if m.error { Icon::ArrowUp } else { Icon::Check };
                            let colour = if m.error { RED } else { CYAN };
                            if m.error {
                                ui.label(body(&m.text).color(RED_TEXT));
                            } else {
                                kit::icon_line(ui, icon, colour, body(&m.text));
                            }
                        });
                }
            });
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    fn popup(&mut self, ctx: &egui::Context) {
        let Some(p) = &self.popup else { return };
        if Instant::now() >= p.until {
            self.popup = None;
            return;
        }
        let mode = p.mode;
        let colour = mode_colour(mode);
        let s = self.link.get();
        let line = format!(
            "{} · {}",
            describe_fans(mode, s.settings.as_ref()),
            describe_lighting(s.settings.as_ref().and_then(|x| x.lighting.in_use(mode)))
        );
        drop(s);
        let inner = vec2(380.0, 176.0);
        let size = inner + Vec2::splat(HALO * 2.0);
        let screen = ctx.input(|i| i.viewport().monitor_size).unwrap_or(vec2(1920.0, 1080.0));
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of("mode_popup"),
            ViewportBuilder::default()
                .with_title("Lapwind")
                .with_inner_size(size)
                .with_position(pos2((screen.x - size.x) / 2.0, screen.y * 0.70))
                .with_decorations(false)
                .with_transparent(true)
                .with_resizable(false)
                .with_always_on_top()
                .with_taskbar(false)
                .with_active(false),
            |ui, _| {
                let rect = Rect::from_min_size(Pos2::new(HALO, HALO), inner);
                let painter = ui.painter();
                painter.add(
                    Shadow { offset: [0, 0], blur: 40, spread: 0, color: alpha(colour, 0x44) }
                        .as_shape(rect, 14),
                );
                painter.rect(rect, 14.0, alpha(PANEL, 0xEE), Stroke::new(1.0, colour), StrokeKind::Inside);
                let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(24.0, 22.0))));
                ui.spacing_mut().item_spacing.y = 14.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                    icons::draw(ui.painter(), r, Icon::Logo, colour, 2.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(
                            RichText::new("FAN MODE")
                                .font(text_font(12.0))
                                .extra_letter_spacing(1.2)
                                .color(TEXT_2),
                        );
                        ui.label(
                            RichText::new(mode.name().to_uppercase())
                                .font(display(34.0))
                                .extra_letter_spacing(2.7)
                                .color(colour),
                        );
                    });
                });
                mode_cells(&mut ui, mode);
                ui.label(tiny(line.clone(), MUTED));
            },
        );
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    fn tray_menu(&mut self, ctx: &egui::Context) {
        let Some(menu) = &mut self.tray_menu else { return };
        let s = self.link.get();
        let status = s.status.clone();
        drop(s);
        let inner = vec2(360.0, 436.0);
        // No margin: Windows gives the menu window its own outline and shadow.
        let size = inner;
        // Above and left of the click, as a tray menu opens; kept on the screen.
        let screen = ctx.input(|i| i.viewport().monitor_size).unwrap_or(vec2(1920.0, 1080.0));
        let pos = pos2(
            (menu.at.x - size.x).clamp(0.0, (screen.x - size.x).max(0.0)),
            (menu.at.y - size.y).clamp(0.0, (screen.y - size.y).max(0.0)),
        );
        let mut chosen = None;
        let mut close = false;
        let focused_before = menu.focused;
        let mut focused_now = focused_before;
        let settled = menu.opened.elapsed() > Duration::from_millis(300);
        let id = ViewportId::from_hash_of("tray_menu");
        if !focused_before {
            // Windows lets the program the tray click went to bring its window to the front.
            ctx.send_viewport_cmd_to(id, ViewportCommand::Focus);
        }
        ctx.show_viewport_immediate(
            id,
            ViewportBuilder::default()
                .with_title("Lapwind menu")
                .with_inner_size(size)
                .with_position(pos)
                .with_decorations(false)
                .with_transparent(true)
                .with_resizable(false)
                .with_always_on_top()
                .with_taskbar(false)
                .with_active(true),
            |ui, _| {
                let focused = ui.input(|i| i.viewport().focused);
                if focused == Some(true) {
                    focused_now = true;
                } else if focused == Some(false) && focused_before {
                    close = true;
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
                // In case the menu never got focus: a click anywhere else closes it, as Windows menus do.
                let outside = ui.input(|i| i.viewport().outer_rect.map(|r| r * i.pixels_per_point));
                if settled && outside.is_some_and(clicked_outside) {
                    close = true;
                }
                let rect = Rect::from_min_size(Pos2::ZERO, inner);
                let painter = ui.painter();
                painter.rect(rect, 12.0, PANEL, Stroke::new(1.0, BORDER_STRONG), StrokeKind::Inside);
                let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(8.0)));
                chosen = tray_menu_rows(&mut ui, status.as_ref());
            },
        );
        if let Some(menu) = &mut self.tray_menu {
            menu.focused = focused_now;
        }
        if let Some(c) = chosen {
            self.choose(c, ctx);
            close = true;
        }
        if close {
            self.tray_menu = None;
        } else {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }
}

/// The pop-up's three mode cells, the chosen one filled.
fn mode_cells(ui: &mut Ui, mode: Mode) {
    let width = (ui.available_width() - 12.0) / 3.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for m in Mode::ALL {
            let (r, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
            let on = m == mode;
            let c = mode_colour(m);
            ui.painter().rect_filled(r, 6.0, if on { c } else { RAISED });
            let font = if on { semibold(12.0) } else { text_font(12.0) };
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                m.name(),
                font,
                if on { kit::on_colour(c) } else { TEXT_2 },
            );
        }
    });
}

/// The tray menu's contents: readings, modes, max fans, open, reset, quit.
fn tray_menu_rows(ui: &mut Ui, status: Option<&lapwind_core::protocol::Status>) -> Option<MenuChoice> {
    let mut chosen = None;
    let r = status.and_then(|s| s.reading);
    ui.spacing_mut().item_spacing.y = 2.0;
    Frame::new().inner_margin(Margin { left: 12, right: 12, top: 10, bottom: 12 }).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.columns(3, |cols| {
            let fans = r.map_or("--".into(), |r| theme::thousands(u32::from(r.fan_rpm[0].max(r.fan_rpm[1]))));
            for (col, (name, value, colour)) in cols.iter_mut().zip([
                ("CPU", theme::temp(r.map(|r| r.cpu_c)), CPU),
                ("GPU", theme::temp(r.map(|r| r.gpu_c)), GPU),
                ("Fans", fans, TEXT),
            ]) {
                col.spacing_mut().item_spacing.y = 0.0;
                col.label(
                    RichText::new(name.to_uppercase())
                        .font(text_font(11.0))
                        .extra_letter_spacing(0.9)
                        .color(MUTED),
                );
                col.label(RichText::new(value).font(display(22.0)).color(colour));
            }
        });
    });
    separator(ui);
    let mode = status.map(|s| s.mode);
    for m in Mode::ALL {
        let on = mode == Some(m);
        if menu_row(ui, m.name(), on, mode_colour(m), TEXT, true).clicked() {
            chosen = Some(MenuChoice::Mode(m));
        }
    }
    separator(ui);
    if menu_row(ui, "Open Lapwind", false, CYAN, TEXT, false).clicked() {
        chosen = Some(MenuChoice::Open);
    }
    if menu_row(ui, "Reset to firmware automatic", false, CYAN, RED_TEXT, false).clicked() {
        chosen = Some(MenuChoice::Reset);
    }
    if menu_row(ui, "Quit app (fans stay on the firmware curve)", false, CYAN, TEXT_2, false).clicked() {
        chosen = Some(MenuChoice::Quit);
    }
    chosen
}

fn separator(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
    ui.painter().line_segment(
        [pos2(r.left(), r.center().y), pos2(r.right(), r.center().y)],
        Stroke::new(1.0, BORDER),
    );
}

/// One tray menu row. Mode rows (`radio`) are 44 px with a tick when chosen.
fn menu_row(
    ui: &mut Ui,
    text: &str,
    on: bool,
    accent: Color32,
    colour: Color32,
    radio: bool,
) -> egui::Response {
    let h = if radio { 44.0 } else { 40.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter();
    let (fill, text_colour) = if on {
        let dim = if accent == ORANGE {
            ORANGE_DIM
        } else if accent == RED {
            RED_DIM
        } else {
            CYAN_DIM
        };
        let soft = if accent == ORANGE {
            ORANGE_SOFT
        } else if accent == RED {
            RED_TEXT
        } else {
            CYAN
        };
        (dim, soft)
    } else if resp.hovered() {
        (HOVER, colour)
    } else {
        (Color32::TRANSPARENT, colour)
    };
    p.rect_filled(rect, 8.0, fill);
    if on {
        let r = Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), Vec2::splat(16.0));
        icons::draw(p, r, Icon::Check, accent, 3.0);
    }
    let font = if on { semibold(14.0) } else { text_font(14.0) };
    p.text(pos2(rect.left() + 40.0, rect.center().y), Align2::LEFT_CENTER, text, font, text_colour);
    resp
}

fn window_button(ui: &mut Ui, icon: Icon, close: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 32.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 4.0, if close { RED } else { HOVER });
    }
    let colour = if resp.hovered() { TEXT } else { MUTED };
    icons::draw(ui.painter(), Rect::from_center_size(rect.center(), Vec2::splat(12.0)), icon, colour, 1.0);
    resp
}

/// "CPU 62 °C · GPU 55 °C · Fans 52%" with the temperatures in their colours.
fn readings_line(cpu: u8, gpu: u8, fans: u8) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let mut add = |t: &str, font: egui::FontId, c: Color32| {
        job.append(t, 0.0, egui::TextFormat { font_id: font, color: c, ..Default::default() });
    };
    add("CPU ", text_font(13.0), MUTED);
    add(&format!("{cpu} °C"), semibold(13.0), CPU);
    add(" · GPU ", text_font(13.0), MUTED);
    add(&format!("{gpu} °C"), semibold(13.0), GPU);
    add(&format!(" · Fans {fans}%"), text_font(13.0), MUTED);
    job
}

fn uptime(s: u64) -> String {
    match s {
        0..3600 => format!("{} min", s / 60),
        _ => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

impl eframe::App for LapwindApp {
    /// Transparent, so the pop-up and tray menu can show their glow; the window paints every
    /// pixel of its own.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    /// Runs also while the window is hidden, whenever the tray or the shortcut wakes the app.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.hide_frames > 0 && !self.visible {
            self.hide_frames -= 1;
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            ctx.request_repaint();
        }
        if let Some(tray) = &self.tray {
            for a in tray.actions() {
                match a {
                    Action::Open => self.show_window(ctx),
                    Action::Menu(at) => {
                        let ppp = ctx.native_pixels_per_point().unwrap_or(1.0);
                        self.tray_menu = Some(TrayMenu {
                            at: (at.to_vec2() / ppp).to_pos2(),
                            focused: false,
                            opened: Instant::now(),
                        });
                    }
                }
            }
        }
        if let Some(tray) = &mut self.tray {
            tray.update(self.link.get().status.as_ref());
        }
        if self.hotkey.pressed() {
            let current = self.link.get().status.as_ref().map(|s| s.mode);
            if let Some(m) = current {
                let next = match m {
                    Mode::Quiet => Mode::Gaming,
                    Mode::Gaming => Mode::Turbo,
                    Mode::Turbo => Mode::Quiet,
                };
                self.link.send(Request::SetMode { mode: next });
                if self.config.popup {
                    self.popup = Some(Popup { mode: next, until: Instant::now() + POPUP_FOR });
                }
            }
        }
        // A mode's lighting previewed on the keys ends when its page is left.
        let showing = self.visible && self.page == Page::Lighting;
        self.lighting.keep_preview(ctx, &self.link, showing);
        if (self.popup.is_some() || self.tray_menu.is_some()) && !self.visible {
            // The pop-up and menu are drawn from the window's pass, which a hidden window skips.
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Closing the window (Alt+F4 too) hides it to the tray; "Quit" in the tray ends the app.
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting && self.tray.is_some() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.hide_window(&ctx);
        }

        Panel::top("title")
            .exact_size(TITLE_H)
            .frame(Frame::new().fill(PANEL).inner_margin(Margin { left: 20, right: 8, top: 0, bottom: 0 }))
            .show(ui, |ui| self.title_bar(ui));
        Panel::left("nav")
            .resizable(false)
            .exact_size(232.0)
            .frame(Frame::new().fill(PANEL).inner_margin(Margin::symmetric(12, 20)))
            .show(ui, |ui| self.nav(ui));
        egui::CentralPanel::default().frame(Frame::new().fill(BG)).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                Frame::new().inner_margin(Margin { left: 32, right: 32, top: 28, bottom: 32 }).show(
                    ui,
                    |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 18.0;
                        let link = self.link.clone();
                        let shared = link.get();
                        match self.page {
                            Page::Dashboard => dashboard::show(ui, &link, &shared),
                            Page::Curves => self.curves.show(ui, &link, &shared),
                            Page::Lighting => self.lighting.show(ui, &link, &shared),
                            Page::Settings => {
                                self.settings.show(ui, &link, &shared, &mut self.config, &mut self.hotkey)
                            }
                        }
                    },
                );
            });
        });
        // A thin frame, as the design's window edge.
        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("lapwind_edge")))
            .rect_stroke(
                ctx.content_rect(),
                CornerRadius::ZERO,
                Stroke::new(1.0, BORDER),
                StrokeKind::Inside,
            );
        self.resize_edges(&ctx);
        self.messages(&ctx);
        self.popup(&ctx);
        self.tray_menu(&ctx);
    }
}

/// True while a mouse button is down outside `rect` (physical screen pixels).
#[cfg(windows)]
fn clicked_outside(rect: Rect) -> bool {
    use windows_sys::Win32::{
        Foundation::POINT,
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON},
            WindowsAndMessaging::GetCursorPos,
        },
    };
    // SAFETY: plain Win32 queries with no pointers kept; `p` outlives the call.
    let down = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
        .iter()
        .any(|&k| unsafe { GetAsyncKeyState(i32::from(k)) } as u16 & 0x8000 != 0);
    let mut p = POINT { x: 0, y: 0 };
    down && unsafe { GetCursorPos(&mut p) } != 0 && !rect.contains(pos2(p.x as f32, p.y as f32))
}

#[cfg(not(windows))]
fn clicked_outside(_rect: Rect) -> bool {
    false
}
