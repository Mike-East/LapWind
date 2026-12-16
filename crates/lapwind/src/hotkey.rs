//! The shortcut that cycles the fan modes, working while other programs have the focus.

use std::{str::FromStr, sync::mpsc};

use eframe::egui;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};

pub struct Hotkey {
    manager: Option<GlobalHotKeyManager>,
    current: Option<HotKey>,
    rx: mpsc::Receiver<GlobalHotKeyEvent>,
    /// Why the shortcut is not working, if it is not.
    pub problem: Option<String>,
}

impl Hotkey {
    /// Must be made on the window's thread, which runs the message loop the shortcut needs.
    pub fn new(ctx: &egui::Context) -> Hotkey {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
            let _ = tx.send(e);
            // Wakes the app even with the window hidden.
            ctx.request_repaint();
        }));
        let (manager, problem) = match GlobalHotKeyManager::new() {
            Ok(m) => (Some(m), None),
            Err(e) => (None, Some(format!("keyboard shortcuts are not available: {e}"))),
        };
        Hotkey { manager, current: None, rx, problem }
    }

    /// Replaces the shortcut; empty text removes it. On failure the old one is gone too, and the
    /// reason is kept in `problem`.
    pub fn set(&mut self, text: &str) {
        let Some(m) = &self.manager else { return };
        if let Some(old) = self.current.take() {
            let _ = m.unregister(old);
        }
        self.problem = None;
        if text.trim().is_empty() {
            return;
        }
        match HotKey::from_str(text) {
            Err(e) => self.problem = Some(format!("\"{text}\" is not a shortcut: {e}")),
            Ok(k) => match m.register(k) {
                Ok(()) => self.current = Some(k),
                Err(_) => {
                    self.problem = Some(format!(
                        "{} is taken by another program (or another copy of Lapwind). Choose another.",
                        text.replace('+', " + ")
                    ));
                }
            },
        }
    }

    /// True once for each press since the last call.
    pub fn pressed(&self) -> bool {
        let mut hit = false;
        while let Ok(e) = self.rx.try_recv() {
            if e.state == HotKeyState::Pressed && self.current.is_some_and(|k| k.id() == e.id) {
                hit = true;
            }
        }
        hit
    }
}

/// The shortcut for a key pressed in the window, as text the shortcut parser accepts
/// ("Ctrl+Alt+F"); `None` without Ctrl or Alt, so ordinary typing is never taken.
pub fn from_key(key: egui::Key, m: egui::Modifiers) -> Option<String> {
    if !(m.ctrl || m.alt) {
        return None;
    }
    let mut s = String::new();
    if m.ctrl {
        s.push_str("Ctrl+");
    }
    if m.alt {
        s.push_str("Alt+");
    }
    if m.shift {
        s.push_str("Shift+");
    }
    s.push_str(key.name());
    Some(s)
}
