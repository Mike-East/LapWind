//! Settings and safety: the user's preferences on the left, the limits no setting can change on
//! the right.

use eframe::egui::{self, RichText, Sense, Ui, Vec2};
use lapwind_core::{
    curve::{HYSTERESIS_C, MIN_PERCENT},
    protocol::{Request, TRIAL_S},
    safety::{FULL_SPEED_AT_C, RELEASE_AT_C},
};

use crate::{
    config::AppConfig,
    dashboard::verdict_text,
    hotkey::{self, Hotkey},
    icons::{self, Icon},
    kit::{self, CardStyle},
    link::{Link, Shared},
    theme::*,
};

#[derive(Default)]
pub struct SettingsPage {
    /// Waiting for the user to press a new shortcut.
    capturing: bool,
    saved_problem: Option<String>,
}

fn value(text: impl Into<String>) -> RichText {
    RichText::new(text).font(semibold(14.0)).color(TEXT)
}

impl SettingsPage {
    pub fn show(&mut self, ui: &mut Ui, link: &Link, s: &Shared, config: &mut AppConfig, hk: &mut Hotkey) {
        kit::page_header(
            ui,
            "Settings and safety",
            "Your preferences on the left. Limits no setting can change on the right.",
            |_| {},
        );
        kit::row(ui, "settings", &[1.0, 1.0], |i, ui, _| {
            ui.spacing_mut().item_spacing.y = kit::GAP;
            if i == 0 {
                self.left(ui, config, hk);
            } else {
                right(ui, link, s);
            }
        });
    }

    fn left(&mut self, ui: &mut Ui, config: &mut AppConfig, hk: &mut Hotkey) {
        kit::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(h2("Power profiles"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(tiny("WITH THE INSTALLED VERSION", MUTED));
                });
            });
            for item in [
                "Switch mode when the charger is plugged in or removed",
                "Start with Windows, in the tray",
                "Restore settings after sleep",
            ] {
                kit::checkbox_enabled(ui, &mut false, item, false);
            }
            ui.label(small("These need the service installed (milestone 5).", MUTED));
        });

        kit::card(ui, |ui| {
            ui.label(h2("Keyboard shortcut"));
            ui.label(body("Cycle fan modes: Quiet, Gaming, Turbo").color(TEXT_2));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if self.capturing {
                    kit::note(ui, CYAN_DIM, CYAN, |ui| {
                        ui.label(small("Press the new shortcut (with Ctrl or Alt), or Esc to cancel", CYAN));
                    });
                    let pressed = ui.input(|i| {
                        i.events.iter().find_map(|e| match e {
                            egui::Event::Key { key, pressed: true, modifiers, .. } => {
                                Some((*key, *modifiers))
                            }
                            _ => None,
                        })
                    });
                    match pressed {
                        Some((egui::Key::Escape, _)) => self.capturing = false,
                        Some((key, m)) => {
                            if let Some(text) = hotkey::from_key(key, m) {
                                hk.set(&text);
                                config.hotkey = text;
                                self.saved_problem = config.save().err();
                                self.capturing = false;
                            }
                        }
                        None => {}
                    }
                } else {
                    if config.hotkey.is_empty() {
                        ui.label(body("None").color(MUTED));
                    } else {
                        let parts: Vec<String> = config.hotkey.split('+').map(str::to_string).collect();
                        for (n, part) in parts.iter().enumerate() {
                            if n > 0 {
                                ui.label(body("+").color(MUTED));
                            }
                            kit::kbd(ui, part);
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if !config.hotkey.is_empty() && kit::small_button(ui, "Remove", true).clicked() {
                            hk.set("");
                            config.hotkey.clear();
                            self.saved_problem = config.save().err();
                        }
                        if kit::small_button(ui, "Change", true).clicked() {
                            self.capturing = true;
                        }
                    });
                }
            });
            if let Some(p) = &hk.problem {
                ui.label(small(p, RED_TEXT));
            }
        });

        kit::card(ui, |ui| {
            ui.label(h2("General"));
            if kit::checkbox(ui, &mut config.popup, "Show a short on-screen message when the mode changes") {
                self.saved_problem = config.save().err();
            }
            ui.label(small("Graphs keep the last hour, in memory only.", MUTED));
            if let Some(p) = &self.saved_problem {
                ui.label(small(p, RED_TEXT));
            }
        });
    }
}

fn right(ui: &mut Ui, link: &Link, s: &Shared) {
    kit::card_with(ui, CardStyle::tinted(alpha(RED, 0x55)), 0.0, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let (r, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
            icons::draw(ui.painter(), r, Icon::Lock, RED_LABEL, 2.0);
            ui.label(h2("Fixed limits"));
        });
        ui.label(small("Built into the service. No setting or app can change them.", MUTED));
        kit::facts(
            ui,
            &[
                ("Minimum fan speed with a curve", value(format!("{MIN_PERCENT}%"))),
                ("Full speed, either chip", value(format!("{FULL_SPEED_AT_C} °C")).color(RED_TEXT)),
                ("Full speed ends when both are at or below", value(format!("{RELEASE_AT_C} °C"))),
                ("Slow down only after a drop of", value(format!("{HYSTERESIS_C} °C"))),
                ("Curves use a temperature averaged over", value("a few seconds")),
                ("A new fan setting reverts unless kept, after", value(format!("{TRIAL_S} s"))),
            ],
        );
    });

    kit::card(ui, |ui| {
        ui.label(h2("Laptop and firmware"));
        let mut rows = vec![("Model", value("GK7NXXR · tested"))];
        match &s.status {
            Some(st) => {
                rows.push(("Service", value(format!("running, version {}", st.version))));
                rows.push(("Running for", value(uptime(st.uptime_s))));
                let tables = if st.fans.active {
                    "loaded and read back"
                } else if st.fans.applying {
                    "loading"
                } else {
                    "off (firmware automatic)"
                };
                rows.push(("Custom fan tables", value(tables)));
                kit::facts(ui, &rows);
                if let Some(v) = verdict_text(st.safety) {
                    kit::icon_line(ui, Icon::ArrowUp, ORANGE, small(v, ORANGE_SOFT));
                }
            }
            None => {
                kit::facts(ui, &rows);
                ui.label(small(s.problem.as_deref().unwrap_or("Service not connected"), RED_TEXT));
            }
        }
    });

    kit::card_with(ui, CardStyle { fill: RED_DIM, ..CardStyle::tinted(alpha(RED, 0x66)) }, 0.0, |ui| {
        ui.horizontal(|ui| {
            let text_w = (ui.available_width() - 245.0).max(160.0);
            ui.vertical(|ui| {
                ui.set_max_width(text_w);
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(h2("Reset"));
                ui.label(small(
                    "Turn custom curves off and hand the fans back to the firmware, in Quiet.",
                    TEXT_SOFT,
                ));
                ui.label(small("Works without the app too: lapwind-cli reset", MUTED));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if kit::danger(ui, "Reset to firmware automatic", s.status.is_some()).clicked() {
                    link.send(Request::Reset);
                }
            });
        });
    });
}

fn uptime(s: u64) -> String {
    match s {
        s if s < 60 => format!("{s} s"),
        s if s < 3600 => format!("{} min", s / 60),
        s => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}
