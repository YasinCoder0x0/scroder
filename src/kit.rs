//! Shared controls drawn from the theme's tokens: icon buttons, tab strips,
//! compact value fields, section headers and panel frames.

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, FontId, Rect, Response,
    Sense, Stroke, StrokeKind, Ui, Vec2,
};

use crate::icons::{self, Icon};
use crate::theme::{self, pal, CONTROL_H, ICON, RADIUS, TEXT_BODY, TEXT_SMALL};

/// "Name (Shortcut)", the form every tooltip takes.
pub fn tip(name: &str, shortcut: Option<&str>) -> String {
    match shortcut {
        Some(key) => format!("{name} ({key})"),
        None => name.to_string(),
    }
}

/// A keyboard focus ring around `rect`.
pub fn focus_ring(ui: &Ui, response: &Response, rect: Rect) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(RADIUS + 2),
            Stroke::new(2.0, pal().focus),
            StrokeKind::Outside,
        );
    }
}

/// A square icon button, 28 px with a 16 px icon. `active` marks the chosen
/// tool or a toggle that is on, the only use of the accent besides the main
/// action.
pub fn icon_button(ui: &mut Ui, icon: Icon, tooltip: &str, active: bool) -> Response {
    icon_button_sized(ui, icon, tooltip, active, CONTROL_H)
}

pub fn icon_button_sized(
    ui: &mut Ui,
    icon: Icon,
    tooltip: &str,
    active: bool,
    size: f32,
) -> Response {
    let p = pal();
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| {
        if active {
            egui::WidgetInfo::selected(egui::Role::Button, enabled, true, tooltip)
        } else {
            egui::WidgetInfo::labeled(egui::Role::Button, enabled, tooltip)
        }
    });
    let hovered = response.hovered() && enabled;
    let painter = ui.painter();
    if active && enabled {
        painter.rect_filled(
            rect,
            CornerRadius::same(RADIUS),
            if hovered { p.accent_hover } else { p.accent },
        );
    } else if hovered {
        painter.rect_filled(rect, CornerRadius::same(RADIUS), p.surface_hover);
    }
    let color = if !enabled {
        p.muted_dim
    } else if active {
        p.on_accent
    } else if hovered {
        p.text
    } else {
        p.muted
    };
    let icon_size = ICON.min(size - 8.0).max(10.0);
    icons::paint(
        painter,
        Rect::from_center_size(rect.center(), Vec2::splat(icon_size)),
        icon,
        color,
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    focus_ring(ui, &response, rect);
    response.on_hover_text(tooltip)
}

/// A row of text tabs sharing the available width; returns true when the
/// choice changed.
pub fn tab_strip(ui: &mut Ui, id: &str, current: &mut usize, labels: &[&str]) -> bool {
    let p = pal();
    let mut changed = false;
    let count = labels.len().max(1) as f32;
    let tab_w = ((ui.available_width() - theme::GAP * (count - 1.0)) / count).max(24.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::GAP;
        for (i, label) in labels.iter().enumerate() {
            let selected = *current == i;
            let font = FontId::new(TEXT_BODY, if selected { theme::bold() } else { egui::FontFamily::Proportional });
            let galley = ui.painter().layout_no_wrap((*label).to_string(), font, p.text);
            let size = vec2(tab_w, CONTROL_H);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let response = ui.interact(rect, ui.scope_id().with((id, i)), Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Tab, true, selected, *label)
            });
            let hovered = response.hovered();
            if selected {
                ui.painter().rect_filled(rect, CornerRadius::same(RADIUS), p.surface_hover);
            } else if hovered {
                ui.painter().rect_filled(rect, CornerRadius::same(RADIUS), p.surface_elevated);
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let fg = if selected || hovered { p.text } else { p.muted };
            ui.painter().galley(
                pos2(rect.center().x - galley.size().x / 2.0, rect.center().y - galley.size().y / 2.0),
                galley,
                fg,
            );
            focus_ring(ui, &response, rect);
            if response.clicked() && !selected {
                *current = i;
                changed = true;
            }
        }
    });
    changed
}

/// A small heading inside a panel, such as "Transform".
pub fn section(ui: &mut Ui, title: &str) {
    let p = pal();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), CONTROL_H), Sense::hover());
    ui.painter().text(
        pos2(rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        title,
        FontId::new(TEXT_SMALL, theme::bold()),
        p.muted,
    );
}

/// A thin upright divider between groups of buttons in a toolbar.
pub fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, 20.0), Sense::hover());
    ui.painter().line_segment(
        [rect.center_top(), rect.center_bottom()],
        Stroke::new(1.0, pal().surface_hover),
    );
}

#[allow(clippy::too_many_arguments)]
/// A compact number that can be dragged or typed: an optional dim prefix
/// such as "X", the value and its unit, on a raised field.
pub fn value_field<N: egui::emath::Numeric>(
    ui: &mut Ui,
    prefix: &str,
    value: &mut N,
    speed: f64,
    range: std::ops::RangeInclusive<N>,
    suffix: &str,
    decimals: usize,
    width: f32,
) -> Response {
    let p = pal();
    ui.scope(|ui| {
        let visuals = &mut ui.visuals_mut().widgets;
        visuals.inactive.weak_bg_fill = p.surface_elevated;
        visuals.hovered.weak_bg_fill = p.surface_hover;
        visuals.active.weak_bg_fill = p.surface_hover;
        ui.spacing_mut().interact_size.y = CONTROL_H - 4.0;
        let mut drag = egui::DragValue::new(value)
            .speed(speed)
            .range(range)
            .suffix(suffix)
            .max_decimals(decimals)
            .min_decimals(decimals.min(1));
        if !prefix.is_empty() {
            drag = drag.prefix(format!("{prefix}  "));
        }
        ui.add_sized(vec2(width, CONTROL_H - 4.0), drag)
    })
    .inner
}

/// The colors of a raised secondary button, for code that paints its own.
pub fn raised_fill(hovered: bool) -> Color32 {
    if hovered {
        pal().surface_hover
    } else {
        pal().surface_elevated
    }
}

/// A raised button showing the current choice and a chevron; open its menu
/// with `egui::Popup::menu(&response)`.
pub fn dropdown_button(ui: &mut Ui, text: &str, tooltip: &str) -> Response {
    let p = pal();
    let font = FontId::proportional(TEXT_SMALL);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, p.text);
    let size = vec2(galley.size().x + 30.0, CONTROL_H);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, tooltip));
    let hovered = response.hovered() && enabled;
    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS), raised_fill(hovered));
    let fg = if enabled { p.text } else { p.muted_dim };
    ui.painter().galley(
        pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0),
        galley,
        fg,
    );
    let c = pos2(rect.right() - 12.0, rect.center().y + 1.0);
    ui.painter().add(egui::Shape::convex_polygon(
        vec![c + vec2(-4.0, -2.5), c + vec2(4.0, -2.5), c + vec2(0.0, 2.5)],
        if enabled { p.muted } else { p.muted_dim },
        Stroke::NONE,
    ));
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    focus_ring(ui, &response, rect);
    response.on_hover_text(tooltip)
}

/// An on/off switch; returns its response (`changed()` when flipped).
pub fn switch(ui: &mut Ui, on: &mut bool, tooltip: &str) -> Response {
    let p = pal();
    let (rect, mut response) = ui.allocate_exact_size(vec2(32.0, 18.0), Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, *on, tooltip));
    if response.clicked() && enabled {
        *on = !*on;
        response.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(response.id, *on, theme::MOTION_SECS);
    let hovered = response.hovered() && enabled;
    let track = if !enabled {
        p.surface_elevated
    } else if *on {
        if hovered { p.accent_hover } else { p.accent }
    } else if hovered {
        p.surface_active
    } else {
        p.toggle_off
    };
    ui.painter().rect_filled(rect, CornerRadius::same(9), track);
    let x = egui::lerp(rect.left() + 9.0..=rect.right() - 9.0, t);
    let knob = if *on { p.on_accent } else { p.text };
    ui.painter().circle_filled(pos2(x, rect.center().y), 6.0, if enabled { knob } else { p.muted_dim });
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    focus_ring(ui, &response, rect);
    response.on_hover_text(tooltip)
}
