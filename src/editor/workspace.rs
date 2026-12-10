//! The editor's window: the media panel on the left, the preview in the
//! middle, the Inspector on the right and the timeline across the bottom,
//! with resizable, collapsible panels whose sizes are remembered. Also the
//! editor's part of the title bar: the File and View menus, the project
//! name, Undo, Redo, Save and Export.

use egui::{pos2, vec2, CornerRadius, CursorIcon, FontId, Rect, RichText, Sense, Ui};
use serde::{Deserialize, Serialize};

use super::title::{self, Generated};
use super::{Editor, ExportState, InspectorTab, ProjectTab};
use crate::gui::{button_sized, ButtonKind};
use crate::icons::Icon;
use crate::kit;
use crate::theme::{self, pal, GAP, RADIUS_PANEL};
use crate::util;

const LEFT_DEFAULT: f32 = 280.0;
const RIGHT_DEFAULT: f32 = 300.0;
const LEFT_MIN: f32 = 220.0;
const RIGHT_MIN: f32 = 260.0;
const SIDE_MAX: f32 = 460.0;
const CENTER_MIN: f32 = 420.0;
const TOP_MIN: f32 = 220.0;
const TIMELINE_MIN: f32 = 170.0;

/// Panel sizes and which side panels are shown, kept between sessions.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Layout {
    left_w: f32,
    right_w: f32,
    /// Zero until the timeline is resized: then it follows the window.
    timeline_h: f32,
    left_open: bool,
    right_open: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            left_w: LEFT_DEFAULT,
            right_w: RIGHT_DEFAULT,
            timeline_h: 0.0,
            left_open: true,
            right_open: true,
        }
    }
}

impl Layout {
    fn path() -> Option<std::path::PathBuf> {
        util::config_dir().map(|dir| dir.join("editor-layout.json"))
    }

    pub(super) fn load() -> Self {
        Self::path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn save(&self) {
        let Some(path) = Self::path() else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, text);
        }
    }

    /// Where each panel goes in `area`. Side panels shrink, then close
    /// (the media panel first), when the preview would get too narrow.
    fn rects(&self, area: Rect) -> Rects {
        let auto_h = (area.height() * 0.34).clamp(200.0, 360.0);
        let max_tl = (area.height() - GAP - TOP_MIN).max(TIMELINE_MIN);
        let timeline_h = if self.timeline_h > 0.0 { self.timeline_h } else { auto_h }
            .clamp(TIMELINE_MIN, max_tl);
        let top = Rect::from_min_max(area.min, pos2(area.right(), area.bottom() - timeline_h - GAP));
        let timeline = Rect::from_min_max(pos2(area.left(), top.bottom() + GAP), area.max);

        let mut left = if self.left_open { self.left_w.clamp(LEFT_MIN, SIDE_MAX) } else { 0.0 };
        let mut right = if self.right_open { self.right_w.clamp(RIGHT_MIN, SIDE_MAX) } else { 0.0 };
        let need = |l: f32, r: f32| {
            l + r + CENTER_MIN + if l > 0.0 { GAP } else { 0.0 } + if r > 0.0 { GAP } else { 0.0 }
        };
        if need(left, right) > top.width() {
            left = left.min(LEFT_MIN);
            right = right.min(RIGHT_MIN);
        }
        if need(left, right) > top.width() {
            left = 0.0;
        }
        if need(left, right) > top.width() {
            right = 0.0;
        }

        let left_rect = (left > 0.0)
            .then(|| Rect::from_min_max(top.min, pos2(top.left() + left, top.bottom())));
        let right_rect = (right > 0.0)
            .then(|| Rect::from_min_max(pos2(top.right() - right, top.top()), top.max));
        let center = Rect::from_min_max(
            pos2(left_rect.map_or(top.left(), |r| r.right() + GAP), top.top()),
            pos2(right_rect.map_or(top.right(), |r| r.left() - GAP), top.bottom()),
        );
        Rects {
            left: left_rect,
            center,
            right: right_rect,
            timeline,
            split_left: left_rect.map(|r| gutter_v(r.right(), top)),
            split_right: right_rect.map(|r| gutter_v(r.left() - GAP, top)),
            split_h: Rect::from_min_max(
                pos2(area.left(), top.bottom()),
                pos2(area.right(), timeline.top()),
            ),
        }
    }
}

fn gutter_v(x: f32, top: Rect) -> Rect {
    Rect::from_min_max(pos2(x, top.top()), pos2(x + GAP, top.bottom()))
}

struct Rects {
    left: Option<Rect>,
    center: Rect,
    right: Option<Rect>,
    timeline: Rect,
    split_left: Option<Rect>,
    split_right: Option<Rect>,
    split_h: Rect,
}

/// "Ctrl+K", or "⌘K" on a Mac.
pub fn cmd(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("⌘{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

/// Draws one panel: its surface, then `draw` inside it, clipped to it.
fn panel(ui: &mut Ui, rect: Rect, draw: impl FnOnce(&mut Ui)) {
    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS_PANEL), pal().surface);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.shrink_clip_rect(rect);
    child.set_min_size(rect.size());
    draw(&mut child);
}

/// A resize handle in the gap between two panels.
fn splitter(ui: &mut Ui, id: &str, rect: Rect, horizontal: bool) -> egui::Response {
    let hit = if horizontal { rect.expand2(vec2(0.0, 3.0)) } else { rect.expand2(vec2(3.0, 0.0)) };
    let response = ui.interact(hit, ui.scope_id().with(id), Sense::click_and_drag());
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(if horizontal {
            CursorIcon::ResizeVertical
        } else {
            CursorIcon::ResizeHorizontal
        });
        let bar = if horizontal {
            Rect::from_center_size(rect.center(), vec2(40.0, 3.0))
        } else {
            Rect::from_center_size(rect.center(), vec2(3.0, 40.0))
        };
        ui.painter()
            .rect_filled(bar, CornerRadius::same(2), pal().border_hi);
    }
    response.on_hover_text("Drag to resize")
}

impl Editor {
    /// Lays out and draws the four panels in `area`.
    pub(super) fn workspace(&mut self, ui: &mut Ui, area: Rect) {
        let rects = self.layout.rects(area);
        if let Some(rect) = rects.left {
            panel(ui, rect, |ui| self.project_panel(ui));
        }
        panel(ui, rects.center, |ui| self.program_panel(ui));
        if let Some(rect) = rects.right {
            panel(ui, rect, |ui| self.inspector_panel(ui));
        }
        panel(ui, rects.timeline, |ui| self.timeline_panel(ui));

        let mut changed = false;
        if let Some(rect) = rects.split_left {
            let r = splitter(ui, "split-left", rect, false);
            if let Some(pos) = r.interact_pointer_pos().filter(|_| r.dragged()) {
                self.layout.left_w = (pos.x - area.left() - GAP / 2.0).clamp(LEFT_MIN, SIDE_MAX);
            }
            changed |= r.drag_stopped();
            if r.double_clicked() {
                self.layout.left_open = false;
                changed = true;
            }
        }
        if let Some(rect) = rects.split_right {
            let r = splitter(ui, "split-right", rect, false);
            if let Some(pos) = r.interact_pointer_pos().filter(|_| r.dragged()) {
                self.layout.right_w = (area.right() - pos.x - GAP / 2.0).clamp(RIGHT_MIN, SIDE_MAX);
            }
            changed |= r.drag_stopped();
            if r.double_clicked() {
                self.layout.right_open = false;
                changed = true;
            }
        }
        let r = splitter(ui, "split-timeline", rects.split_h, true);
        if let Some(pos) = r.interact_pointer_pos().filter(|_| r.dragged()) {
            let max = (area.height() - GAP - TOP_MIN).max(TIMELINE_MIN);
            self.layout.timeline_h = (area.bottom() - pos.y - GAP / 2.0).clamp(TIMELINE_MIN, max);
        }
        changed |= r.drag_stopped();
        if changed {
            self.layout.save();
        }

        self.draw_notice(ui, rects.center);
    }

    /// A short message near the bottom of the preview, such as "Select a
    /// clip on the timeline first.", that fades after a few seconds.
    fn draw_notice(&mut self, ui: &mut Ui, area: Rect) {
        let Some(text) = self.notice.clone() else {
            self.notice_since = None;
            return;
        };
        let now = ui.input(|i| i.time);
        let since = *self.notice_since.get_or_insert(now);
        let age = (now - since) as f32;
        const SHOW: f32 = 4.0;
        const FADE: f32 = 0.4;
        if age > SHOW + FADE {
            self.notice = None;
            self.notice_since = None;
            return;
        }
        let alpha = if age > SHOW { 1.0 - (age - SHOW) / FADE } else { 1.0 };
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        let p = pal();
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::NULL.with("editor-notice"),
        ));
        let galley = painter.layout(
            text,
            FontId::proportional(theme::TEXT_BODY),
            p.text.gamma_multiply(alpha),
            (area.width() - 80.0).max(120.0),
        );
        let size = galley.size() + vec2(28.0, 16.0);
        let rect = Rect::from_center_size(
            pos2(area.center().x, area.bottom() - 64.0 - size.y / 2.0),
            size,
        );
        painter.rect_filled(
            rect,
            CornerRadius::same(theme::RADIUS),
            p.surface_hover.gamma_multiply(alpha),
        );
        painter.galley(rect.min + vec2(14.0, 8.0), galley, p.text);
    }

    /// The left of the title bar: the File and View menus and the project.
    pub fn title_bar_left(&mut self, ui: &mut Ui) {
        let p = pal();
        let ctx = ui.ctx().clone();
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.menu_button(RichText::new("File").size(theme::TEXT_BODY), |ui| {
            ui.set_min_width(230.0);
            self.file_menu(ui, &ctx);
        });
        ui.menu_button(RichText::new("View").size(theme::TEXT_BODY), |ui| {
            ui.set_min_width(230.0);
            self.view_menu(ui);
        });
        ui.add_space(10.0);
        ui.spacing_mut().item_spacing.x = 8.0;
        let name = self.project_name();
        let saved = if self.clips.is_empty() {
            None
        } else if self.dirty || self.project_path.is_none() {
            Some("Not saved")
        } else {
            Some("Saved")
        };
        ui.label(
            RichText::new(name)
                .size(theme::TEXT_BODY)
                .family(theme::bold())
                .color(p.text),
        );
        let (w, h) = self.project_size();
        let mut info = format!("{w}×{h} · {} fps", self.export_fps);
        if let Some(saved) = saved {
            info = format!("{saved} · {info}");
        }
        if ui.available_width() > 200.0 {
            ui.label(RichText::new(info).size(theme::TEXT_SMALL).color(p.muted));
        }
    }

    fn file_menu(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let has_clips = !self.clips.is_empty();
        if ui.button("Import Media…").clicked() {
            self.import_dialog(ctx);
        }
        ui.menu_button("New Title", |ui| {
            for template in title::Template::ALL {
                if ui.button(template.label()).clicked() {
                    self.add_generated(Generated::Title(template.spec()));
                }
            }
        });
        if ui.button("New Color Matte").clicked() {
            self.add_generated(Generated::Color([20, 24, 32]));
        }
        ui.separator();
        if ui
            .add(egui::Button::new("Open Project…").shortcut_text(cmd("O")))
            .clicked()
        {
            self.open_project_dialog(ctx);
        }
        if ui
            .add_enabled(has_clips, egui::Button::new("Save Project").shortcut_text(cmd("S")))
            .clicked()
        {
            self.save_project(false);
        }
        if ui
            .add_enabled(
                has_clips,
                egui::Button::new("Save Project As…").shortcut_text(cmd("Shift+S")),
            )
            .clicked()
        {
            self.save_project(true);
        }
        ui.separator();
        let can_export = has_clips && !self.is_exporting();
        if ui
            .add_enabled(can_export, egui::Button::new("Export…").shortcut_text(cmd("M")))
            .clicked()
        {
            self.open_export();
        }
        if ui
            .add_enabled(
                has_clips,
                egui::Button::new("Export Frame as PNG…").shortcut_text(cmd("Shift+E")),
            )
            .clicked()
        {
            self.export_frame();
        }
        if ui
            .add_enabled(has_clips, egui::Button::new("Export Edit Decision List…"))
            .on_hover_text("For other editing and finishing tools")
            .clicked()
        {
            self.export_edl();
        }
    }

    fn view_menu(&mut self, ui: &mut Ui) {
        let mut changed = false;
        changed |= ui.checkbox(&mut self.layout.left_open, "Media Panel").changed();
        changed |= ui.checkbox(&mut self.layout.right_open, "Inspector").changed();
        ui.separator();
        for (tab, label) in [
            (InspectorTab::EffectControls, "Clip Properties"),
            (InspectorTab::Sequence, "Sequence Settings"),
            (InspectorTab::Scopes, "Scopes"),
            (InspectorTab::Source, "Source Monitor"),
        ] {
            if ui.radio(self.inspector_tab == tab, label).clicked() {
                self.show_in_inspector(tab);
                changed |= !self.layout.right_open;
                self.layout.right_open = true;
                ui.close();
            }
        }
        ui.separator();
        if ui.button("Keyboard Shortcuts").clicked() {
            self.project_tab = ProjectTab::Shortcuts;
            changed |= !self.layout.left_open;
            self.layout.left_open = true;
            ui.close();
        }
        if ui.button("Reset Layout").clicked() {
            self.layout = Layout::default();
            changed = true;
            ui.close();
        }
        if changed {
            self.layout.save();
        }
    }

    pub(super) fn show_in_inspector(&mut self, tab: InspectorTab) {
        self.inspector_tab = tab;
        if tab == InspectorTab::Scopes {
            // Show the frame on screen right away.
            self.frame_key = None;
        }
    }

    pub(super) fn open_export(&mut self) {
        self.stop();
        self.export = ExportState::Settings;
    }

    /// Undo, Redo and Save, drawn right to left before the settings button.
    pub fn title_bar_edit(&mut self, ui: &mut Ui) {
        let has_clips = !self.clips.is_empty();
        ui.add_enabled_ui(has_clips, |ui| {
            if kit::icon_button(ui, Icon::Save, &kit::tip("Save project", Some(&cmd("S"))), false)
                .clicked()
            {
                self.save_project(false);
            }
        });
        let redo_key = if cfg!(target_os = "macos") { "⌘⇧Z".to_string() } else { cmd("Y") };
        ui.add_enabled_ui(!self.redo.is_empty(), |ui| {
            if kit::icon_button(ui, Icon::Redo, &kit::tip("Redo", Some(&redo_key)), false).clicked() {
                self.redo();
            }
        });
        ui.add_enabled_ui(!self.undo.is_empty(), |ui| {
            if kit::icon_button(ui, Icon::Undo, &kit::tip("Undo", Some(&cmd("Z"))), false).clicked() {
                self.undo();
            }
        });
    }

    /// The Export button, at the right of the title bar.
    pub fn title_bar_export(&mut self, ui: &mut Ui) {
        let enabled = !self.clips.is_empty() && !self.is_exporting();
        ui.add_enabled_ui(enabled, |ui| {
            if button_sized(ui, Some(Icon::Export), "Export", ButtonKind::Primary, 92.0, theme::CONTROL_H)
                .on_hover_text(kit::tip("Export", Some(&cmd("M"))))
                .clicked()
            {
                self.open_export();
            }
        });
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(w: f32, h: f32) -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h))
    }

    #[test]
    fn panels_take_their_sizes_and_the_preview_gets_the_rest() {
        let r = Layout::default().rects(area(1600.0, 850.0));
        assert_eq!(r.left.unwrap().width(), LEFT_DEFAULT);
        assert_eq!(r.right.unwrap().width(), RIGHT_DEFAULT);
        assert_eq!(r.center.width(), 1600.0 - LEFT_DEFAULT - RIGHT_DEFAULT - 2.0 * GAP);
        assert_eq!(r.timeline.width(), 1600.0);
        assert_eq!(r.timeline.height(), (850.0f32 * 0.34).clamp(200.0, 360.0));
        assert_eq!(r.center.bottom() + GAP, r.timeline.top());
    }

    #[test]
    fn narrow_windows_close_the_media_panel_then_the_inspector() {
        let r = Layout::default().rects(area(900.0, 600.0));
        assert!(r.left.is_none());
        assert_eq!(r.right.unwrap().width(), RIGHT_MIN);
        assert!(r.center.width() >= CENTER_MIN);

        let r = Layout::default().rects(area(600.0, 600.0));
        assert!(r.left.is_none() && r.right.is_none());
        assert_eq!(r.center.width(), 600.0);
    }

    #[test]
    fn a_resized_timeline_keeps_room_for_the_preview() {
        let layout = Layout { timeline_h: 2000.0, ..Layout::default() };
        let r = layout.rects(area(1200.0, 700.0));
        assert_eq!(r.center.height(), TOP_MIN);
        let layout = Layout { timeline_h: 10.0, ..Layout::default() };
        assert_eq!(layout.rects(area(1200.0, 700.0)).timeline.height(), TIMELINE_MIN);
    }
}
