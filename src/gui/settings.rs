//! The Settings window: every preference in one place, grouped into
//! sections, so the recorder, the screenshot window and the editor stay free
//! for the work itself.

use egui::{
    pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Margin, Rect, RichText,
    Sense, Stroke, StrokeKind, Vec2,
};

use super::{
    button_sized, icon_button_sized, info_note, segmented_sized, select_enum, select_index, App,
    ButtonKind, Quality, CONTROL_H,
};
use crate::icons::{self, Icon};
use crate::media::{truncate, AspectRatio, Codec, Corner};
use crate::theme::{self, pal};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SettingsSection {
    #[default]
    Recording,
    AudioCamera,
    Storage,
    Shortcuts,
    About,
}

impl SettingsSection {
    const ALL: [SettingsSection; 5] = [
        SettingsSection::Recording,
        SettingsSection::AudioCamera,
        SettingsSection::Storage,
        SettingsSection::Shortcuts,
        SettingsSection::About,
    ];

    fn label(self) -> &'static str {
        match self {
            SettingsSection::Recording => "Recording",
            SettingsSection::AudioCamera => "Audio & Camera",
            SettingsSection::Storage => "Storage",
            SettingsSection::Shortcuts => "Shortcuts",
            SettingsSection::About => "About",
        }
    }

    fn summary(self) -> &'static str {
        match self {
            SettingsSection::Recording => "Video format and how recordings start and stop",
            SettingsSection::AudioCamera => "What you hear and see in recordings",
            SettingsSection::Storage => "Where recordings and screenshots are saved",
            SettingsSection::Shortcuts => "Keys that control recording",
            SettingsSection::About => "Version and system information",
        }
    }

    fn icon(self) -> Icon {
        match self {
            SettingsSection::Recording => Icon::Film,
            SettingsSection::AudioCamera => Icon::Microphone,
            SettingsSection::Storage => Icon::Folder,
            SettingsSection::Shortcuts => Icon::Keyboard,
            SettingsSection::About => Icon::Info,
        }
    }
}

const WINDOW_W: f32 = 760.0;
const BODY_H: f32 = 470.0;
const NAV_W: f32 = 176.0;
/// Width of the label column in the forms.
const LABEL_W: f32 = 150.0;
const SWITCH: Vec2 = vec2(34.0, 18.0);
const ROW_H: f32 = 42.0;

impl App {
    pub(super) fn open_settings(&mut self) {
        self.settings_open = true;
    }

    /// Debug builds: `SCRODER_UI_SNAPSHOT_SETTINGS=recording|audio|storage|
    /// shortcuts|about` opens Settings at that section, for interface
    /// snapshots.
    pub(super) fn snapshot_settings(&mut self) {
        static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !cfg!(debug_assertions) || DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let Ok(which) = std::env::var("SCRODER_UI_SNAPSHOT_SETTINGS") else {
            return;
        };
        self.settings_section = match which.as_str() {
            "audio" => SettingsSection::AudioCamera,
            "storage" => SettingsSection::Storage,
            "shortcuts" => SettingsSection::Shortcuts,
            "about" => SettingsSection::About,
            _ => SettingsSection::Recording,
        };
        self.settings_open = true;
    }

    pub(super) fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let p = pal();
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::NULL.with("settings-window"))
            .frame(
                egui::Frame::new()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(theme::RADIUS_PANEL))
                    .inner_margin(Margin::ZERO),
            )
            .show(ctx, |ui| {
                ui.set_width(WINDOW_W.min(ctx.content_rect().width() - 40.0));
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

                // Title bar
                egui::Frame::new()
                    .inner_margin(Margin::symmetric(18, 12))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Settings")
                                    .size(15.0)
                                    .family(theme::bold())
                                    .color(p.text),
                            );
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if icon_button_sized(ui, Icon::Close, "Close (Esc)", 26.0).clicked()
                                {
                                    close = true;
                                }
                            });
                        });
                    });
                separator(ui);

                let body_h = BODY_H.min(ctx.content_rect().height() - 160.0).max(240.0);
                ui.horizontal_top(|ui| {
                    // Sections
                    egui::Frame::new()
                        .fill(p.panel_top)
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(NAV_W - 20.0);
                            ui.set_height(body_h - 20.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                for section in SettingsSection::ALL {
                                    if nav_item(ui, section, self.settings_section == section) {
                                        self.settings_section = section;
                                    }
                                }
                            });
                        });
                    let (line, _) = ui.allocate_exact_size(vec2(1.0, body_h), Sense::hover());
                    ui.painter().rect_filled(line, 0.0, p.border_soft);

                    // Content
                    ui.vertical(|ui| {
                        ui.set_height(body_h);
                        egui::ScrollArea::vertical()
                            .id_salt(("settings-scroll", self.settings_section as u8))
                            .auto_shrink([false, false])
                            .max_height(body_h)
                            .show(ui, |ui| {
                                egui::Frame::new()
                                    .inner_margin(Margin::symmetric(22, 16))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                                        self.settings_content(ui);
                                    });
                            });
                    });
                });

                separator(ui);
                egui::Frame::new()
                    .inner_margin(Margin::symmetric(18, 10))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if button_sized(ui, None, "Done", ButtonKind::Primary, 88.0, 30.0)
                                .clicked()
                            {
                                close = true;
                            }
                            ui.add_space(12.0);
                            ui.label(
                                RichText::new("Changes are saved automatically")
                                    .size(11.5)
                                    .color(p.muted_dim),
                            );
                        });
                    });
            });
        if close || modal.should_close() {
            self.settings_open = false;
        }
    }

    fn settings_content(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let section = self.settings_section;
        ui.label(
            RichText::new(section.label())
                .size(16.0)
                .family(theme::bold())
                .color(p.text),
        );
        ui.label(RichText::new(section.summary()).size(12.0).color(p.muted));
        ui.add_space(12.0);

        let locked = self.is_busy()
            && matches!(
                section,
                SettingsSection::Recording
                    | SettingsSection::AudioCamera
                    | SettingsSection::Storage
            );
        if locked {
            info_note(
                ui,
                Icon::Info,
                "These settings can be changed once the current recording ends.",
                p.caution,
            );
            ui.add_space(8.0);
        }
        ui.add_enabled_ui(!locked, |ui| match section {
            SettingsSection::Recording => self.recording_section(ui),
            SettingsSection::AudioCamera => self.audio_section(ui),
            SettingsSection::Storage => self.folder_rows(ui),
            SettingsSection::Shortcuts => self.shortcuts_section(ui),
            SettingsSection::About => self.about_section(ui),
        });
    }

    fn recording_section(&mut self, ui: &mut egui::Ui) {
        group_title(ui, "VIDEO");
        form_row(ui, "Frame rate", |ui| {
            segmented_sized(
                ui,
                "fps",
                &mut self.fps,
                &[
                    (24u32, None, "24"),
                    (30, None, "30"),
                    (60, None, "60"),
                    (120, None, "120"),
                ],
                vec2(ui.available_width().min(300.0), 26.0),
            );
        });
        form_row(ui, "Quality", |ui| {
            select_fixed(ui, |ui| {
                select_enum(
                    ui,
                    "quality",
                    self.quality.label(),
                    &Quality::ALL.map(|q| (q, q.label())),
                    &mut self.quality,
                );
            });
        });
        form_row(ui, "Codec", |ui| {
            select_fixed(ui, |ui| {
                if self.caps.hevc {
                    select_enum(
                        ui,
                        "codec",
                        self.codec.label(),
                        &[(Codec::H264, "H.264"), (Codec::Hevc, "HEVC (H.265)")],
                        &mut self.codec,
                    );
                } else {
                    ui.add_enabled_ui(false, |ui| {
                        select_enum(
                            ui,
                            "codec",
                            "H.264",
                            &[(Codec::H264, "H.264")],
                            &mut self.codec,
                        );
                    })
                    .response
                    .on_disabled_hover_text("HEVC is not available with this encoder");
                }
            });
        });
        form_row(ui, "Aspect ratio", |ui| {
            let before = self.aspect_ratio;
            let options: Vec<(AspectRatio, &str)> =
                AspectRatio::ALL.iter().map(|r| (*r, r.label())).collect();
            select_fixed(ui, |ui| {
                select_enum(
                    ui,
                    "recorder_aspect_ratio",
                    self.aspect_ratio.label(),
                    &options,
                    &mut self.aspect_ratio,
                );
            });
            if before != self.aspect_ratio && self.region_enabled {
                self.apply_ratio_to_region();
            }
        });
        if self.aspect_ratio != AspectRatio::Auto && !self.region_active() {
            form_row(ui, "Fill", |ui| {
                segmented_sized(
                    ui,
                    "recorder_aspect_crop",
                    &mut self.aspect_crop,
                    &[(true, None, "Crop"), (false, None, "Fit")],
                    vec2(ui.available_width().min(300.0), 26.0),
                );
            });
        }

        ui.add_space(14.0);
        group_title(ui, "RECORDING");
        form_row(ui, "Countdown", |ui| {
            segmented_sized(
                ui,
                "countdown",
                &mut self.countdown_secs,
                &[
                    (0u8, None, "Off"),
                    (3, None, "3s"),
                    (5, None, "5s"),
                    (10, None, "10s"),
                ],
                vec2(ui.available_width().min(300.0), 26.0),
            );
        });
        form_row(ui, "Stop after", |ui| {
            let options = [
                (0u64, "No limit"),
                (60, "1 minute"),
                (300, "5 minutes"),
                (600, "10 minutes"),
                (1800, "30 minutes"),
                (3600, "1 hour"),
            ];
            let current = options
                .iter()
                .find(|(v, _)| *v == self.max_duration_secs)
                .map(|(_, l)| *l)
                .unwrap_or("Custom");
            select_fixed(ui, |ui| {
                select_enum(
                    ui,
                    "max_duration",
                    current,
                    &options,
                    &mut self.max_duration_secs,
                );
            });
        });
        form_switch(
            ui,
            "opt-cursor",
            "Show cursor",
            &mut self.capture_cursor,
            "Include the mouse pointer in recordings",
        );
        if self.capture_cursor && crate::backend::InputPoller::available() {
            form_switch(
                ui,
                "opt-cursor-editable",
                "Editable cursor",
                &mut self.editable_cursor,
                "Record the cursor on its own so the editor can smooth, enlarge or hide it and                  show clicks. Other players show it once the video is exported",
            );
        }
        form_switch(
            ui,
            "opt-minimize",
            "Hide while capturing",
            &mut self.minimize_on_record,
            "Minimize the Scroder window while a recording or screenshot is taken. Turn it off to capture Scroder itself",
        );
    }

    fn audio_section(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let sys_available = self.caps.system_audio;
        let mut sys_on = self.system_audio && sys_available;
        let sys_tip = self
            .caps
            .system_audio_note
            .clone()
            .unwrap_or_else(|| "Record the sound playing on this computer".into());
        switch_row(
            ui,
            "input-system",
            Icon::Speaker,
            "System audio",
            if sys_available {
                "Sound playing on this computer"
            } else {
                "Not available"
            },
            &mut sys_on,
            sys_available,
            &sys_tip,
        );
        if sys_available {
            self.system_audio = sys_on;
        }
        row_divider(ui);
        switch_row(
            ui,
            "input-mic",
            Icon::Microphone,
            "Microphone",
            "Default input device",
            &mut self.microphone,
            true,
            "Record your microphone",
        );
        row_divider(ui);
        let cam_available = !self.webcam_devices.is_empty();
        let cam_detail = if cam_available {
            self.webcam_devices
                .get(self.webcam_device)
                .map(|s| truncate(s, 40))
                .unwrap_or_else(|| "Camera".into())
        } else {
            "No camera found".into()
        };
        switch_row(
            ui,
            "input-cam",
            Icon::Camera,
            "Webcam overlay",
            &cam_detail,
            &mut self.webcam_enabled,
            cam_available,
            "Show your webcam in a corner of the recording",
        );
        ui.spacing_mut().item_spacing.y = 6.0;
        if cam_available {
            ui.add_space(14.0);
            group_title(ui, "WEBCAM");
            ui.add_enabled_ui(self.webcam_enabled, |ui| self.webcam_options(ui));
        }
    }

    fn webcam_options(&mut self, ui: &mut egui::Ui) {
        form_row(ui, "Camera", |ui| {
            let labels: Vec<String> = self
                .webcam_devices
                .iter()
                .map(|n| truncate(n, 40))
                .collect();
            let current = labels
                .get(self.webcam_device)
                .cloned()
                .unwrap_or_else(|| "Camera".into());
            select_fixed(ui, |ui| {
                select_index(
                    ui,
                    "webcam_device",
                    &current,
                    &labels,
                    &mut self.webcam_device,
                );
            });
            if icon_button_sized(ui, Icon::Refresh, "Refresh cameras", CONTROL_H).clicked() {
                self.refresh_webcams();
            }
        });
        form_row(ui, "Size", |ui| {
            ui.spacing_mut().slider_width = 200.0;
            ui.add(
                egui::Slider::new(&mut self.webcam_size, 8..=60)
                    .suffix("%")
                    .show_value(true),
            )
            .on_hover_text("Overlay size, as a share of the video height");
        });
        form_row(ui, "Position", |ui| {
            select_fixed(ui, |ui| {
                select_enum(
                    ui,
                    "webcam_corner",
                    self.webcam_corner.label(),
                    &Corner::ALL.map(|c| (c, c.label())),
                    &mut self.webcam_corner,
                );
            });
        });
        form_switch(
            ui,
            "webcam-mirror",
            "Mirror",
            &mut self.webcam_mirror,
            "Flip the webcam image horizontally",
        );
    }

    fn shortcuts_section(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        if self.caps.global_hotkeys {
            form_switch(
                ui,
                "opt-hotkeys",
                "Global hotkeys",
                &mut self.hotkeys_enabled,
                "Use the keys below from any app, not only while Scroder is focused",
            );
            ui.add_space(8.0);
        }
        group_title(ui, "KEYS");
        for (key, action) in [
            ("F9", "Start or stop recording"),
            ("F10", "Pause or resume recording"),
            ("F11", "Take a screenshot"),
            ("Esc", "Cancel the countdown or the area selector"),
            ("Enter", "Capture in the area selector"),
            ("Ctrl + ,", "Open Settings"),
        ] {
            ui.horizontal(|ui| {
                ui.set_min_height(CONTROL_H);
                ui.allocate_ui_with_layout(
                    vec2(96.0, CONTROL_H),
                    egui::Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_min_width(96.0);
                        key_badge(ui, key);
                    },
                );
                ui.label(RichText::new(action).size(12.5).color(p.text_soft));
            });
        }
        if let Some(err) = &self.hotkey_error {
            ui.add_space(8.0);
            info_note(
                ui,
                Icon::Alert,
                &format!("Global hotkeys unavailable: {err}"),
                p.caution,
            );
        } else if let Some(note) = &self.caps.hotkey_note {
            ui.add_space(8.0);
            info_note(ui, Icon::Keyboard, note, p.muted_dim);
        }
    }

    fn about_section(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        ui.horizontal(|ui| {
            ui.add(
                egui::Image::new(&self.logo_texture)
                    .fit_to_exact_size(Vec2::splat(44.0))
                    .corner_radius(CornerRadius::same(8)),
            );
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(crate::APP_NAME)
                        .size(15.0)
                        .family(theme::bold())
                        .color(p.text),
                );
                ui.label(
                    RichText::new(format!("Version {}", crate::VERSION))
                        .size(12.0)
                        .color(p.muted),
                );
            });
        });
        ui.add_space(14.0);
        group_title(ui, "SYSTEM");
        form_row(ui, "Platform", |ui| value_text(ui, self.caps.platform));
        let encoder = self.caps.encoder_label.clone();
        form_row(ui, "Video encoder", |ui| value_text(ui, &encoder));
        ui.add_space(14.0);
        ui.label(
            RichText::new(format!("Copyright © 2026 {}", crate::COPYRIGHT_HOLDER))
                .size(11.5)
                .color(p.text_soft),
        );
        ui.add_space(2.0);
        ui.label(
            RichText::new(
                "Scroder is free software released under the MIT license. It includes \
                 open source components under their own licenses: FFmpeg (LGPL/GPL), the \
                 Inter font (SIL Open Font License), the Lucide icons (ISC) and Rust \
                 libraries (MIT, Apache 2.0 and similar). Their notices are in LICENSE.txt \
                 and THIRD-PARTY-LICENSES.txt next to the app.",
            )
            .size(11.5)
            .color(p.muted),
        );
        ui.add_space(6.0);
        ui.hyperlink_to(
            RichText::new("Source code and license")
                .size(11.5)
                .color(p.accent_hi)
                .underline(),
            "https://github.com/YasinCoder0x0/scroder",
        );
    }
}

fn separator(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, pal().border_soft);
}

fn nav_item(ui: &mut egui::Ui, section: SettingsSection, selected: bool) -> bool {
    let p = pal();
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let hovered = resp.hovered();
    if selected {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), p.accent_tint);
    } else if hovered {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), p.surface_hover);
    }
    let fg = if selected { p.text } else { p.text_soft };
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), Vec2::splat(15.0)),
        section.icon(),
        if selected { p.accent_hi } else { p.muted },
    );
    ui.painter().text(
        pos2(rect.left() + 32.0, rect.center().y),
        Align2::LEFT_CENTER,
        section.label(),
        FontId::new(
            12.5,
            if selected {
                theme::bold()
            } else {
                egui::FontFamily::Proportional
            },
        ),
        fg,
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.clicked()
}

fn group_title(ui: &mut egui::Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .size(10.0)
            .family(theme::bold())
            .color(pal().muted_dim),
    );
    ui.add_space(2.0);
}

fn value_text(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(pal().text));
}

fn key_badge(ui: &mut egui::Ui, key: &str) {
    let p = pal();
    let galley = ui
        .painter()
        .layout_no_wrap(key.to_string(), FontId::monospace(11.5), p.text);
    let (rect, _) = ui.allocate_exact_size(galley.size() + vec2(16.0, 8.0), Sense::hover());
    ui.painter().rect(
        rect,
        CornerRadius::same(4),
        p.input_bg,
        Stroke::new(1.0, p.border_hi),
        StrokeKind::Inside,
    );
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, p.text);
}

/// A dropdown of a fixed, comfortable width.
fn select_fixed(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width().min(260.0), CONTROL_H),
        egui::Layout::left_to_right(Align::Center),
        add,
    );
}

/// A label in a fixed-width column followed by its control.
fn form_row(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    let p = pal();
    ui.horizontal(|ui| {
        ui.set_min_height(CONTROL_H);
        let (rect, _) = ui.allocate_exact_size(vec2(LABEL_W, CONTROL_H), Sense::hover());
        let mut job = egui::text::LayoutJob::simple_singleline(
            label.to_string(),
            FontId::proportional(12.5),
            p.text_soft,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(LABEL_W - 8.0);
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(
            pos2(rect.left(), rect.center().y - galley.size().y / 2.0),
            galley,
            p.text_soft,
        );
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), CONTROL_H),
            egui::Layout::left_to_right(Align::Center),
            add,
        );
    });
}

/// A form row whose control is an on/off switch.
fn form_switch(ui: &mut egui::Ui, id: &str, label: &str, value: &mut bool, tip: &str) {
    form_row(ui, label, |ui| {
        let (rect, _) = ui.allocate_exact_size(SWITCH, Sense::hover());
        let enabled = ui.is_enabled();
        let resp = ui.interact(
            rect.expand(4.0),
            ui.scope_id().with(id),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        if resp.clicked() {
            *value = !*value;
        }
        paint_switch(ui, rect, *value, enabled, resp.hovered());
        if resp.hovered() && enabled {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        resp.on_hover_text(tip);
    });
}

/// An input: icon, name, a short detail, and a switch at the right. The
/// whole row toggles it.
#[allow(clippy::too_many_arguments)]
fn switch_row(
    ui: &mut egui::Ui,
    id: &str,
    icon: Icon,
    name: &str,
    detail: &str,
    value: &mut bool,
    available: bool,
    tip: &str,
) {
    let p = pal();
    let enabled = available && ui.is_enabled();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
    let resp = ui.interact(
        rect,
        ui.scope_id().with(id),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if resp.clicked() {
        *value = !*value;
    }
    let on = *value && available;
    let hovered = resp.hovered() && enabled;
    if hovered {
        ui.painter().rect_filled(
            rect.expand2(vec2(6.0, -3.0)),
            CornerRadius::same(6),
            p.surface_hover.gamma_multiply(0.6),
        );
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let painter = ui.painter_at(rect.expand(8.0));
    icons::paint(
        &painter,
        Rect::from_center_size(pos2(rect.left() + 9.0, rect.center().y), Vec2::splat(16.0)),
        icon,
        if on { p.accent_hi } else { p.muted_dim },
    );
    let name_color = if available { p.text } else { p.muted_dim };
    let name_galley = painter.layout_no_wrap(
        name.to_string(),
        FontId::new(12.5, theme::bold()),
        name_color,
    );
    let name_pos = pos2(
        rect.left() + 28.0,
        rect.center().y - name_galley.size().y / 2.0,
    );
    let name_w = name_galley.size().x;
    painter.galley(name_pos, name_galley, name_color);
    let switch =
        Rect::from_center_size(pos2(rect.right() - SWITCH.x / 2.0, rect.center().y), SWITCH);
    let mut job = egui::text::LayoutJob::simple_singleline(
        detail.to_string(),
        FontId::proportional(11.5),
        p.muted,
    );
    let detail_x = name_pos.x + name_w + 10.0;
    job.wrap =
        egui::text::TextWrapping::truncate_at_width((switch.left() - 12.0 - detail_x).max(10.0));
    let galley = painter.layout_job(job);
    painter.galley(
        pos2(detail_x, rect.center().y - galley.size().y / 2.0),
        galley,
        p.muted,
    );
    paint_switch(ui, switch, on, enabled, hovered);
    resp.on_hover_text(tip);
}

fn row_divider(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 0.0, pal().border_soft.gamma_multiply(0.7));
}

fn paint_switch(ui: &egui::Ui, rect: Rect, on: bool, enabled: bool, hovered: bool) {
    let p = pal();
    let t = ui.ctx().animate_bool(
        ui.scope_id()
            .with(("switch", rect.min.x as i32, rect.min.y as i32)),
        on,
    );
    let track = if !enabled {
        p.surface_elevated
    } else if on {
        if hovered {
            p.accent_hover
        } else {
            p.accent
        }
    } else if hovered {
        p.border_hi
    } else {
        p.surface_active
    };
    let radius = rect.height() / 2.0;
    ui.painter().rect(
        rect,
        CornerRadius::same(radius as u8),
        track,
        Stroke::new(1.0, if on { Color32::TRANSPARENT } else { p.border }),
        StrokeKind::Inside,
    );
    let knob_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), t);
    ui.painter().circle_filled(
        pos2(knob_x, rect.center().y),
        radius - 3.0,
        if !enabled {
            p.muted_dim
        } else if on {
            p.on_accent
        } else {
            Color32::WHITE
        },
    );
}
