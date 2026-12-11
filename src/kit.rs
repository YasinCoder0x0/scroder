//! Shared controls drawn from the theme's tokens: icon buttons, tab strips,
//! compact value fields, section headers and panel frames.

use egui::{
    pos2, vec2, CornerRadius, CursorIcon, FontId, Rect, Response,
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

/// A row of text tabs, as FilmCraft's panels head their pages: each label
/// at its own width, the shown one in the text color and underlined, the
/// others muted. Returns true when the choice changed.
pub fn tab_strip(ui: &mut Ui, id: &str, current: &mut usize, labels: &[&str]) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (i, label) in labels.iter().enumerate() {
            let selected = *current == i;
            let response = text_tab(ui, ui.scope_id().with((id, i)), label, selected, TEXT_BODY, CONTROL_H);
            if response.clicked() && !selected {
                *current = i;
                changed = true;
            }
        }
    });
    changed
}

/// One underlined text tab; see [`tab_strip`].
pub fn text_tab(ui: &mut Ui, id: egui::Id, label: &str, selected: bool, size: f32, height: f32) -> Response {
    let p = pal();
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), FontId::proportional(size), p.text);
    let (rect, _) = ui.allocate_exact_size(vec2(galley.size().x + 16.0, height), Sense::hover());
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, ui.is_enabled(), selected, label));
    let hovered = response.hovered() && ui.is_enabled();
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let fg = if !ui.is_enabled() {
        p.muted_dim
    } else if selected || hovered {
        p.text
    } else {
        p.muted
    };
    let text_pos = pos2(rect.left() + 8.0, rect.center().y - galley.size().y / 2.0);
    if selected {
        let y = (text_pos.y + galley.size().y + 2.0).min(rect.bottom() - 1.0);
        ui.painter().line_segment(
            [pos2(text_pos.x, y), pos2(text_pos.x + galley.size().x, y)],
            Stroke::new(1.0, p.text),
        );
    }
    ui.painter().galley(text_pos, galley, fg);
    focus_ring(ui, &response, rect);
    response
}

/// Height of a panel's title row.
pub const PANEL_HEAD: f32 = 30.0;

/// A panel's title row in `rect`, as FilmCraft heads its panels: the name
/// underlined in the text color, then the panel menu's glyph. Returns the
/// glyph's response, to open the panel menu from.
pub fn panel_heading(ui: &mut Ui, rect: Rect, title: &str) -> Response {
    let p = pal();
    let galley = ui
        .painter()
        .layout_no_wrap(title.to_string(), FontId::proportional(TEXT_BODY), p.text);
    let pos = pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0);
    let w = galley.size().x;
    let y = pos.y + galley.size().y + 2.0;
    ui.painter()
        .line_segment([pos2(pos.x, y), pos2(pos.x + w, y)], Stroke::new(1.0, p.text));
    ui.painter().galley(pos, galley, p.text);
    let menu = Rect::from_center_size(pos2(pos.x + w + 13.0, rect.center().y), Vec2::splat(20.0));
    let response = ui.interact(menu, ui.scope_id().with(("panel-menu", title)), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.painter().rect_filled(menu, CornerRadius::same(RADIUS), p.surface_hover);
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    icons::paint(
        ui.painter(),
        Rect::from_center_size(menu.center(), Vec2::splat(13.0)),
        Icon::Menu,
        if hovered { p.text } else { p.muted },
    );
    response.on_hover_text(format!("{title} panel menu"))
}

#[allow(clippy::too_many_arguments)]
/// A compact number that can be dragged or typed: an optional dim prefix
/// such as "X", then the value and its unit in blue.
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
        // FilmCraft writes a property's value in blue on the panel itself,
        // with a fill only under the pointer or while it is edited.
        if ui.is_enabled() {
            ui.visuals_mut().override_text_color = Some(p.accent_hi);
        }
        let visuals = &mut ui.visuals_mut().widgets;
        visuals.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
        visuals.hovered.weak_bg_fill = p.surface_hover;
        visuals.active.weak_bg_fill = p.input_bg;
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

/// A dark field showing the current choice and a chevron; open its menu
/// with `egui::Popup::menu(&response)`.
pub fn dropdown_button(ui: &mut Ui, text: &str, tooltip: &str) -> Response {
    let p = pal();
    let font = FontId::proportional(TEXT_SMALL);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, p.text);
    let size = vec2((galley.size().x + 30.0).max(56.0), CONTROL_H - 2.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, tooltip));
    let hovered = response.hovered() && enabled;
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(RADIUS),
        if hovered { p.surface_hover } else { p.input_bg },
    );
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
    let (rect, mut response) = ui.allocate_exact_size(vec2(26.0, 14.0), Sense::click());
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
    ui.painter().rect_filled(rect, CornerRadius::same(7), track);
    let x = egui::lerp(rect.left() + 7.0..=rect.right() - 7.0, t);
    let knob = if *on { p.on_accent } else { p.text };
    ui.painter().circle_filled(pos2(x, rect.center().y), 4.5, if enabled { knob } else { p.muted_dim });
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    focus_ring(ui, &response, rect);
    response.on_hover_text(tooltip)
}
