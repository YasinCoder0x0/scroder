//! The start screen: start a recording, a screenshot or a project, and
//! reopen recent work. Recording and taking screenshots happen in their own
//! small windows (the recorder card and the screenshot window), so the main
//! window holds the projects.

use std::path::{Path, PathBuf};

use egui::{
    pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Margin, Rect, RichText,
    Sense, Stroke, StrokeKind, Vec2,
};

use super::{
    button_sized, command_box, file_name, icon_button_sized, keycap, studio_panel,
    panel_header_with_action, App, ButtonKind, Page, PANEL_GAP, PANEL_TAB_H,
};
use crate::editor::Editor;
use crate::icons::{self, Icon};
use crate::theme::{self, pal};

/// How many projects the start screen remembers.
const MAX_RECENT_PROJECTS: usize = 12;

/// A change of project asked for while the timeline may hold unsaved work.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum ProjectSwitch {
    New,
    /// Open this project file, or choose one when `None`.
    Open(Option<PathBuf>),
}

impl App {
    /// The start screen, under the title bar.
    pub(super) fn home_ui(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let gap = PANEL_GAP as i8;
        let mut action: Option<HomeAction> = None;

        egui::Panel::left("home_actions")
            .resizable(false)
            .exact_size(320.0)
            .frame(egui::Frame::new().fill(p.bg).inner_margin(Margin::same(gap)))
            .show_separator_line(false)
            .show(ui, |ui| {
                studio_panel(ui, |ui| {
                    ui.set_min_height(ui.available_height());
                    egui::Frame::new()
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            action = self.home_actions(ui);
                        });
                });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg).inner_margin(Margin::same(gap)))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = PANEL_GAP;
                if self.saved.is_some() || self.error.is_some() {
                    self.notifications(ui);
                }
                let total = ui.available_height();
                let projects_h = (total * 0.42).clamp(170.0, 330.0);
                if let Some(picked) = self.recent_projects_panel(ui, projects_h) {
                    action = Some(picked);
                }
                let rest = (ui.available_height() - 2.0).max(160.0);
                self.recent_panel(ui, rest);
            });

        if let Some(action) = action {
            self.home_action(action, ui.ctx());
        }
    }

    /// The column of things to start, with the setup notice under them.
    fn home_actions(&mut self, ui: &mut egui::Ui) -> Option<HomeAction> {
        let p = pal();
        let mut action = None;
        ui.label(
            RichText::new("Start")
                .size(theme::TEXT_TITLE)
                .family(theme::bold())
                .color(p.text),
        );
        ui.add_space(10.0);
        ui.spacing_mut().item_spacing.y = 8.0;
        let blocked = self.setup_needed();
        let shortcuts = self.hotkeys_active() || !self.caps.global_hotkeys;
        let card_open = self.live.lock().bar_should_show();
        ui.add_enabled_ui(!blocked, |ui| {
            let (title, detail) = if card_open {
                ("Show Recorder", "The recorder is open")
            } else {
                ("New Recording", "A screen, window or area")
            };
            if action_tile(ui, Icon::Record, RECORD_RED, title, detail, Some("F9"))
                .clicked()
            {
                action = Some(HomeAction::Record);
            }
            if action_tile(
                ui,
                Icon::Screenshot,
                p.accent_hi,
                "New Screenshot",
                "A still image of the screen",
                Some("F11"),
            )
            .clicked()
            {
                action = Some(HomeAction::Screenshot);
            }
        });
        let new_key = crate::editor::cmd("N");
        let open_key = crate::editor::cmd("O");
        if action_tile(
            ui,
            Icon::Plus,
            p.text,
            "New Project",
            "Edit on an empty timeline",
            Some(&new_key),
        )
        .clicked()
        {
            action = Some(HomeAction::Switch(ProjectSwitch::New));
        }
        if action_tile(
            ui,
            Icon::FolderOpen,
            p.text,
            "Open Project…",
            "A saved Scroder project",
            Some(&open_key),
        )
        .clicked()
        {
            action = Some(HomeAction::Switch(ProjectSwitch::Open(None)));
        }

        if !self.caps.missing.is_empty() {
            ui.add_space(8.0);
            let mut recheck = false;
            egui::Frame::new()
                .fill(p.caution_soft)
                .corner_radius(CornerRadius::same(theme::RADIUS))
                .stroke(Stroke::new(1.0, p.caution.gamma_multiply(0.45)))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    for (i, missing) in self.caps.missing.iter().enumerate() {
                        if i > 0 {
                            ui.add_space(8.0);
                        }
                        ui.label(
                            RichText::new(&missing.title)
                                .size(12.5)
                                .family(theme::bold())
                                .color(p.caution),
                        );
                        ui.label(RichText::new(&missing.detail).size(11.5).color(p.text_soft));
                        if let Some(command) = &missing.install_command {
                            ui.add_space(4.0);
                            command_box(ui, command);
                        }
                    }
                    ui.add_space(8.0);
                    if button_sized(
                        ui,
                        Some(Icon::Refresh),
                        "Check again",
                        ButtonKind::Secondary,
                        ui.available_width(),
                        28.0,
                    )
                    .clicked()
                    {
                        recheck = true;
                    }
                });
            if recheck {
                self.recheck_setup(ui.ctx());
            }
        }

        // The global shortcuts, at the foot of the column.
        let foot = 40.0;
        let space = ui.available_height() - foot;
        if space > 0.0 {
            ui.add_space(space);
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (key, what) in [("F9", "Record"), ("F10", "Pause"), ("F11", "Screenshot")] {
                keycap(ui, key);
                ui.label(RichText::new(what).size(theme::TEXT_SMALL).color(p.muted));
                ui.add_space(4.0);
            }
        })
        .response
        .on_hover_text(if shortcuts {
            "These keys work from any app"
        } else {
            "These keys work while Scroder's window is in front"
        });
        action
    }

    /// Projects saved or opened lately, newest first, with the project open
    /// in the editor on top.
    fn recent_projects_panel(&mut self, ui: &mut egui::Ui, height: f32) -> Option<HomeAction> {
        let mut action = None;
        studio_panel(ui, |ui| {
            ui.set_height(height);
            panel_header_with_action(ui, "Recent Projects", |ui| {
                if icon_button_sized(ui, Icon::FolderOpen, "Open a project", 22.0).clicked() {
                    action = Some(HomeAction::Switch(ProjectSwitch::Open(None)));
                }
            });
            egui::Frame::new()
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    let current = self.editor.project_path().map(Path::to_path_buf);
                    let open_now = self.editor.has_clips();
                    let recent: Vec<PathBuf> = self
                        .recent_projects
                        .iter()
                        .map(PathBuf::from)
                        .filter(|path| current.as_ref() != Some(path) || !open_now)
                        .collect();
                    if !open_now && recent.is_empty() {
                        empty_note(
                            ui,
                            Icon::Film,
                            "No projects yet",
                            "Projects you save or open appear here",
                        );
                        return;
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("recent_projects")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            if open_now {
                                let name = self.editor.project_name();
                                let detail = match &current {
                                    Some(path) if self.editor.has_unsaved_edits() => {
                                        format!("Unsaved changes · {}", path.display())
                                    }
                                    Some(path) => path.display().to_string(),
                                    None => "Not saved yet".into(),
                                };
                                if project_row(ui, &name, &detail, "Open in the editor", true)
                                    .clicked()
                                {
                                    action = Some(HomeAction::Continue);
                                }
                            }
                            let mut forget = None;
                            for path in recent {
                                let missing = !path.exists();
                                let name = path
                                    .file_stem()
                                    .map(|s| s.to_string_lossy().to_string())
                                    .unwrap_or_else(|| file_name(&path));
                                let detail = if missing {
                                    format!("Not found · {}", path.display())
                                } else {
                                    path.display().to_string()
                                };
                                let tip = if missing {
                                    "The file was moved or deleted: click to remove it from the list"
                                } else {
                                    "Open this project"
                                };
                                if project_row(ui, &name, &detail, tip, false).clicked() {
                                    if missing {
                                        forget = Some(path);
                                    } else {
                                        action = Some(HomeAction::Switch(ProjectSwitch::Open(
                                            Some(path),
                                        )));
                                    }
                                }
                            }
                            if let Some(path) = forget {
                                let gone = path.to_string_lossy().to_string();
                                self.recent_projects.retain(|p| *p != gone);
                            }
                        });
                });
        });
        action
    }

    fn home_action(&mut self, action: HomeAction, ctx: &egui::Context) {
        match action {
            HomeAction::Record => self.open_recorder_card(ctx),
            HomeAction::Screenshot => self.open_screenshot_window(),
            HomeAction::Continue => self.page = Page::Edit,
            HomeAction::Switch(switch) => self.request_project_switch(switch, ctx),
        }
    }

    /// Starts a new project or opens one, first asking to save the timeline
    /// when it holds unsaved work.
    pub(super) fn request_project_switch(&mut self, switch: ProjectSwitch, ctx: &egui::Context) {
        if let ProjectSwitch::Open(Some(path)) = &switch {
            if self.editor.project_path() == Some(path.as_path()) && self.editor.has_clips() {
                self.page = Page::Edit;
                return;
            }
        }
        if self.editor.needs_save_prompt() {
            self.project_switch = Some(switch);
        } else {
            self.switch_project(switch, ctx);
        }
    }

    fn switch_project(&mut self, switch: ProjectSwitch, ctx: &egui::Context) {
        self.editor.stop();
        match switch {
            ProjectSwitch::New => {
                self.editor = Editor::new(ctx);
                self.page = Page::Edit;
            }
            ProjectSwitch::Open(None) => {
                let before = self.editor.project_path().map(Path::to_path_buf);
                self.editor.open_project_dialog(ctx);
                let after = self.editor.project_path().map(Path::to_path_buf);
                if after.is_some() && after != before {
                    self.page = Page::Edit;
                }
            }
            ProjectSwitch::Open(Some(path)) => {
                if !path.exists() {
                    self.error = Some(format!("{} was moved or deleted.", file_name(&path)));
                    return;
                }
                self.editor.open_project(&path, ctx);
                self.page = Page::Edit;
            }
        }
    }

    /// Asks whether to save the timeline before another project replaces it.
    pub(super) fn project_switch_dialog(&mut self, ctx: &egui::Context) {
        let Some(switch) = self.project_switch.clone() else {
            return;
        };
        let p = pal();
        let name = self.editor.project_name();
        let mut choice: Option<u8> = None;
        let modal = egui::Modal::new(egui::Id::NULL.with("confirm-project-switch"))
            .frame(
                egui::Frame::new()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(theme::RADIUS_PANEL))
                    .inner_margin(Margin::same(18)),
            )
            .show(ctx, |ui| {
                ui.set_width(370.0);
                ui.label(
                    RichText::new(crate::APP_NAME)
                        .size(14.5)
                        .family(theme::bold())
                        .color(p.text),
                );
                ui.add_space(8.0);
                let next = match switch {
                    ProjectSwitch::New => "starting a new project",
                    ProjectSwitch::Open(_) => "opening another project",
                };
                ui.label(
                    RichText::new(format!("Save changes to \"{name}\" before {next}?"))
                        .size(12.5)
                        .color(p.text_soft),
                );
                ui.add_space(16.0);
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if button_sized(ui, None, "Cancel", ButtonKind::Secondary, 80.0, 30.0).clicked()
                    {
                        choice = Some(2);
                    }
                    if button_sized(ui, None, "Don't Save", ButtonKind::Secondary, 96.0, 30.0)
                        .clicked()
                    {
                        choice = Some(1);
                    }
                    if button_sized(ui, None, "Save", ButtonKind::Primary, 80.0, 30.0).clicked() {
                        choice = Some(0);
                    }
                });
            });
        if modal.should_close() && choice.is_none() {
            choice = Some(2);
        }
        match choice {
            Some(0) => {
                if self.editor.save_project(false) {
                    self.project_switch = None;
                    self.switch_project(switch, ctx);
                }
            }
            Some(1) => {
                self.project_switch = None;
                self.editor.discard_autosave();
                self.switch_project(switch, ctx);
            }
            Some(_) => self.project_switch = None,
            None => {}
        }
    }

    /// Keeps the recent projects in step with the project in the editor.
    pub(super) fn track_recent_project(&mut self) {
        let current = self.editor.project_path().map(Path::to_path_buf);
        if current == self.tracked_project {
            return;
        }
        self.tracked_project = current.clone();
        if let Some(path) = current {
            let text = path.to_string_lossy().to_string();
            self.recent_projects.retain(|p| *p != text);
            self.recent_projects.insert(0, text);
            self.recent_projects.truncate(MAX_RECENT_PROJECTS);
        }
    }
}

pub(super) enum HomeAction {
    Record,
    Screenshot,
    Continue,
    Switch(ProjectSwitch),
}

const RECORD_RED: Color32 = Color32::from_rgb(229, 72, 77);

/// A large button with an icon, a title, a line of detail and its key.
fn action_tile(
    ui: &mut egui::Ui,
    icon: Icon,
    icon_color: Color32,
    title: &str,
    detail: &str,
    key: Option<&str>,
) -> egui::Response {
    let p = pal();
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::click());
    let enabled = ui.is_enabled();
    let hovered = response.hovered() && enabled;
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(theme::RADIUS_PANEL),
        if hovered { p.surface_hover } else { p.surface_elevated },
        Stroke::NONE,
        StrokeKind::Inside,
    );
    let dim = |c: Color32| if enabled { c } else { c.gamma_multiply(0.45) };
    let badge = Rect::from_center_size(pos2(rect.left() + 32.0, rect.center().y), Vec2::splat(36.0));
    painter.rect(
        badge,
        CornerRadius::same(theme::RADIUS_PANEL),
        dim(icon_color.gamma_multiply(0.14)),
        Stroke::new(1.0, dim(icon_color.gamma_multiply(0.28))),
        StrokeKind::Inside,
    );
    icons::paint(
        painter,
        Rect::from_center_size(badge.center(), Vec2::splat(18.0)),
        icon,
        dim(icon_color),
    );
    let x = badge.right() + 12.0;
    let key_w = key
        .map(|key| {
            painter
                .layout_no_wrap(
                    key.to_string(),
                    FontId::new(theme::TEXT_SMALL, theme::bold()),
                    p.muted,
                )
                .size()
                .x
                + 12.0
                + 22.0
        })
        .unwrap_or(10.0);
    let room = (rect.right() - key_w - x).max(40.0);
    for (text, font, color, dy) in [
        (
            title,
            FontId::new(theme::TEXT_BODY + 1.0, theme::bold()),
            dim(p.text),
            -9.0,
        ),
        (
            detail,
            FontId::proportional(theme::TEXT_SMALL),
            dim(p.muted),
            10.0,
        ),
    ] {
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        let galley = painter.layout_job(job);
        painter.galley(
            pos2(x, rect.center().y + dy - galley.size().y / 2.0),
            galley,
            color,
        );
    }
    if let Some(key) = key {
        let galley = painter.layout_no_wrap(
            key.to_string(),
            FontId::new(theme::TEXT_SMALL, theme::bold()),
            p.muted,
        );
        let cap = Rect::from_min_size(
            pos2(
                rect.right() - 14.0 - galley.size().x - 12.0,
                rect.center().y - 10.0,
            ),
            vec2(galley.size().x + 12.0, 20.0),
        );
        painter.rect(
            cap,
            CornerRadius::same(theme::RADIUS),
            p.input_bg,
            Stroke::new(1.0, p.border_soft),
            StrokeKind::Inside,
        );
        painter.galley(
            pos2(cap.left() + 6.0, cap.center().y - galley.size().y / 2.0),
            galley,
            dim(p.muted),
        );
    }
    response
}

/// One project in the recent list: its name over its path.
fn project_row(
    ui: &mut egui::Ui,
    name: &str,
    detail: &str,
    tip: &str,
    current: bool,
) -> egui::Response {
    let p = pal();
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(theme::RADIUS),
        if hovered { p.surface_hover } else { p.input_bg },
        Stroke::new(
            1.0,
            if current {
                p.accent.gamma_multiply(0.6)
            } else {
                p.border_soft
            },
        ),
        StrokeKind::Inside,
    );
    let icon_rect = Rect::from_center_size(
        pos2(rect.left() + 22.0, rect.center().y),
        Vec2::splat(18.0),
    );
    icons::paint(
        painter,
        icon_rect,
        Icon::Film,
        if current { p.accent_hi } else { p.muted },
    );
    let x = icon_rect.right() + 12.0;
    let right = rect.right() - if current { 120.0 } else { 12.0 };
    let line = |text: &str, font: FontId, color: Color32, y: f32| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width((right - x).max(40.0));
        let galley = painter.layout_job(job);
        painter.galley(pos2(x, y - galley.size().y / 2.0), galley, color);
    };
    line(
        name,
        FontId::new(theme::TEXT_BODY, theme::bold()),
        p.text,
        rect.center().y - 8.0,
    );
    line(
        detail,
        FontId::proportional(theme::TEXT_SMALL),
        p.muted,
        rect.center().y + 9.0,
    );
    if current {
        painter.text(
            pos2(rect.right() - 14.0, rect.center().y),
            Align2::RIGHT_CENTER,
            "Continue editing",
            FontId::new(theme::TEXT_SMALL, theme::bold()),
            p.accent_hi,
        );
    }
    response.on_hover_text(tip)
}

/// A centered icon, title and line of help for an empty list.
pub(super) fn empty_note(ui: &mut egui::Ui, icon: Icon, title: &str, detail: &str) {
    let p = pal();
    let space = (ui.available_height() - PANEL_TAB_H).max(110.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), space), Sense::hover());
    let c = pos2(rect.center().x, rect.top() + (space * 0.42).max(50.0));
    let painter = ui.painter();
    painter.circle_filled(c - vec2(0.0, 26.0), 24.0, p.surface_elevated);
    icons::paint(
        painter,
        Rect::from_center_size(c - vec2(0.0, 26.0), Vec2::splat(22.0)),
        icon,
        p.muted,
    );
    painter.text(
        c + vec2(0.0, 14.0),
        Align2::CENTER_CENTER,
        title,
        FontId::new(13.0, theme::bold()),
        p.text_soft,
    );
    painter.text(
        c + vec2(0.0, 33.0),
        Align2::CENTER_CENTER,
        detail,
        FontId::proportional(11.5),
        p.muted_dim,
    );
}
