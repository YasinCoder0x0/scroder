//! The Recorder tab's source line: what will be captured and the one control
//! that changes it. Whether to capture a screen, a window or an area is chosen
//! on the floating capture card; everything else lives in Settings.

use egui::{vec2, Align, RichText, Sense, Vec2};

use super::capture_ui::CaptureMode;
use super::{
    button_sized, icon_button_sized, select_index, App, ButtonKind, TargetMode, CONTROL_H,
};
use crate::backend;
use crate::icons::{self, Icon};
use crate::theme::{self, pal};

impl App {
    /// One line under the preview: what will be captured, and the control
    /// that changes it (a display or window, the shared screen, or the area).
    pub(super) fn source_row(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let mode = self.capture_mode();
        let portal = self.caps.portal_source;
        let window = self.mode == TargetMode::Window;
        let saved = portal && backend::has_saved_portal_source(window);
        let detail = match mode {
            CaptureMode::Region => self
                .output_dimensions()
                .map(|(w, h)| format!("{w} × {h} area"))
                .unwrap_or_else(|| "No area chosen yet".into()),
            _ if portal && saved => format!(
                "{} chosen in the sharing dialog",
                if window { "Window" } else { "Screen" }
            ),
            _ if portal => "Chosen when recording starts".into(),
            CaptureMode::Screen => self
                .monitors
                .get(self.selected_monitor)
                .map(|m| m.label())
                .unwrap_or_else(|| "No display found".into()),
            CaptureMode::Window => self
                .windows
                .get(self.selected_window)
                .map(|w| w.label())
                .unwrap_or_else(|| "No window selected".into()),
        };

        let mut adjust_area = false;
        let mut pick_portal = None;
        ui.horizontal(|ui| {
            ui.set_height(CONTROL_H);
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
            icons::paint(ui.painter(), icon_rect, mode.icon(), p.accent_hi);
            ui.add_space(2.0);
            ui.label(
                RichText::new(mode.title())
                    .size(12.5)
                    .family(theme::bold())
                    .color(p.text),
            )
            .on_hover_text("Choose Screen, Window or Region on the capture card (New Recording)");

            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                match mode {
                    CaptureMode::Region => {
                        if button_sized(
                            ui,
                            Some(Icon::Region),
                            "Adjust Area",
                            ButtonKind::Secondary,
                            118.0,
                            CONTROL_H,
                        )
                        .on_hover_text("Move or resize the area on screen")
                        .clicked()
                        {
                            adjust_area = true;
                        }
                        if !portal && self.monitors.len() > 1 {
                            self.monitor_select(ui, 180.0);
                        }
                    }
                    _ if portal => {
                        let what = if window { "Window" } else { "Screen" };
                        let label = if saved {
                            format!("Change {what}…")
                        } else {
                            format!("Choose {what}…")
                        };
                        if button_sized(
                            ui,
                            Some(if window { Icon::Window } else { Icon::Monitor }),
                            &label,
                            ButtonKind::Secondary,
                            136.0,
                            CONTROL_H,
                        )
                        .on_hover_text(format!("Choose the {} to share", what.to_lowercase()))
                        .clicked()
                        {
                            pick_portal = Some(window);
                        }
                    }
                    CaptureMode::Screen => {
                        if icon_button_sized(ui, Icon::Refresh, "Refresh displays", CONTROL_H)
                            .clicked()
                        {
                            self.refresh_sources();
                        }
                        self.monitor_select(ui, 240.0);
                    }
                    CaptureMode::Window => {
                        if icon_button_sized(ui, Icon::Refresh, "Refresh windows", CONTROL_H)
                            .clicked()
                        {
                            self.refresh_windows();
                        }
                        let labels: Vec<String> = self.windows.iter().map(|w| w.label()).collect();
                        let current = labels
                            .get(self.selected_window)
                            .cloned()
                            .unwrap_or_else(|| "No windows found".into());
                        ui.allocate_ui_with_layout(
                            vec2(280.0_f32.min(ui.available_width() * 0.6), CONTROL_H),
                            egui::Layout::left_to_right(Align::Center),
                            |ui| {
                                select_index(
                                    ui,
                                    "window",
                                    &current,
                                    &labels,
                                    &mut self.selected_window,
                                );
                            },
                        );
                    }
                }
                ui.add(
                    egui::Label::new(RichText::new(&detail).size(12.0).color(p.muted)).truncate(),
                )
                .on_hover_text(&detail);
            });
        });

        if adjust_area {
            self.start_region_picker(ui.ctx(), None);
        }
        if let Some(window) = pick_portal {
            self.start_pick_portal_source(window, ui.ctx());
        }
    }

    fn monitor_select(&mut self, ui: &mut egui::Ui, width: f32) {
        let labels: Vec<String> = self.monitors.iter().map(|m| m.label()).collect();
        let current = labels
            .get(self.selected_monitor)
            .cloned()
            .unwrap_or_else(|| "No displays found".into());
        ui.allocate_ui_with_layout(
            vec2(width.min(ui.available_width() * 0.6), CONTROL_H),
            egui::Layout::left_to_right(Align::Center),
            |ui| {
                select_index(ui, "monitor", &current, &labels, &mut self.selected_monitor);
            },
        );
    }
}
