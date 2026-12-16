//! The tray icon. A left click opens the window; a right click opens the design's tray menu,
//! which the app draws itself (see `app.rs`), since a system menu cannot take the design's look.

use std::sync::mpsc;

use eframe::egui;
use lapwind_core::{fan::Mode, protocol::Status};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::theme;

pub enum Action {
    Open,
    /// Open the menu with its corner at this point, in physical pixels.
    Menu(egui::Pos2),
}

pub struct Tray {
    icon: TrayIcon,
    rx: mpsc::Receiver<Action>,
    tooltip: String,
}

impl Tray {
    /// Must be made on the window's thread, which runs the message loop the tray needs.
    pub fn new(ctx: &egui::Context) -> Result<Tray, String> {
        let (rgba, w, h) = theme::icon_rgba();
        let image = Icon::from_rgba(rgba, w, h).map_err(|e| e.to_string())?;
        let icon = TrayIconBuilder::new()
            .with_tooltip("Lapwind")
            .with_icon(image)
            .build()
            .map_err(|e| format!("no tray icon: {e}"))?;

        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            if let TrayIconEvent::Click { button, button_state: MouseButtonState::Up, position, .. } = e {
                let action = match button {
                    MouseButton::Left => Action::Open,
                    MouseButton::Right => Action::Menu(egui::pos2(position.x as f32, position.y as f32)),
                    MouseButton::Middle => return,
                };
                let _ = tx.send(action);
                ctx.request_repaint();
            }
        }));
        Ok(Tray { icon, rx, tooltip: String::new() })
    }

    pub fn actions(&self) -> Vec<Action> {
        self.rx.try_iter().collect()
    }

    /// Keeps the tooltip up to date.
    pub fn update(&mut self, status: Option<&Status>) {
        let tip = match status {
            Some(s) => {
                let mode = s.mode.name();
                match s.reading {
                    Some(r) => format!("Lapwind: {mode} · CPU {} °C · GPU {} °C", r.cpu_c, r.gpu_c),
                    None => format!("Lapwind: {mode}"),
                }
            }
            None => "Lapwind: service not connected".into(),
        };
        if tip != self.tooltip {
            let _ = self.icon.set_tooltip(Some(&tip));
            self.tooltip = tip;
        }
    }
}

/// What a tray menu row does.
#[derive(Clone, Copy)]
pub enum MenuChoice {
    Mode(Mode),
    Open,
    Reset,
    Quit,
}
