//! Colours and hand-drawn controls, laid out like Neewer's Windows app (no artwork of theirs).
use std::sync::Arc;

use eframe::egui::{self, Color32, Key, Sense, Stroke, pos2, vec2};
pub use egui_phosphor::regular as icon;

pub const BG: Color32 = Color32::from_rgb(0x0e, 0x0e, 0x10);
/// The sidebar and cards.
pub const PANEL: Color32 = Color32::from_rgb(0x1e, 0x1e, 0x1e);
pub const CONTROL: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3a);
pub const ACCENT: Color32 = Color32::from_rgb(0x00, 0x57, 0xff);

/// Icons have their own family: Inter has other glyphs at the same code points.
pub fn icons() -> egui::FontFamily {
    egui::FontFamily::Name("icons".into())
}

/// Headings are set in the heavier weight.
fn semibold() -> egui::FontFamily {
    egui::FontFamily::Name("semibold".into())
}

/// Inter for text (fonts/LICENSE-Inter.txt), Phosphor for icons.
fn fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for (name, bytes) in [("inter", &include_bytes!("fonts/Inter-Regular.ttf")[..]), ("inter-semibold", &include_bytes!("fonts/Inter-SemiBold.ttf")[..])] {
        fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_static(bytes)));
    }
    fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "inter".into());
    // only the icon font in this family: the crate's own helper would put Inter first
    fonts.font_data.insert("phosphor".into(), Arc::new(egui::FontData::from_static(egui_phosphor::Variant::Regular.font_bytes())));
    fonts.families.insert(icons(), vec!["phosphor".into()]);
    let mut heavy = fonts.families[&egui::FontFamily::Proportional].clone();
    heavy[0] = "inter-semibold".into();
    fonts.families.insert(semibold(), heavy);
    ctx.set_fonts(fonts);
}

pub fn theme(ctx: &egui::Context) {
    fonts(ctx);
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG;
    visuals.extreme_bg_color = Color32::from_rgb(0x10, 0x10, 0x10); // text boxes
    visuals.selection.bg_fill = ACCENT;
    visuals.selection.stroke.color = Color32::WHITE;
    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_stroke.color = CONTROL;
    widgets.noninteractive.fg_stroke.color = Color32::from_rgb(0xe8, 0xe6, 0xea);
    for (widget, fill) in [(&mut widgets.inactive, CONTROL), (&mut widgets.hovered, Color32::from_rgb(0x48, 0x48, 0x48)), (&mut widgets.active, Color32::from_rgb(0x54, 0x54, 0x54))] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.corner_radius = egui::CornerRadius::same(8);
    }
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals(visuals);
    ctx.all_styles_mut(|style| {
        style.spacing.button_padding = vec2(12.0, 6.0);
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.interact_size.y = 32.0;
        for (kind, size) in [(egui::TextStyle::Body, 14.0), (egui::TextStyle::Button, 14.0)] {
            style.text_styles.insert(kind, egui::FontId::proportional(size));
        }
        style.text_styles.insert(egui::TextStyle::Heading, egui::FontId::new(20.0, semibold()));
    });
}

/// A round button holding an icon; `chosen` paints it in the accent colour.
pub fn round(ui: &mut egui::Ui, text: &str, size: f32, chosen: bool) -> egui::Response {
    let button = egui::Button::new(egui::RichText::new(text).family(icons()).size(16.0)).min_size(vec2(size, size)).corner_radius(size / 2.0);
    let button = if chosen { button.fill(ACCENT) } else { button };
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(0.0, 0.0); // or it grows past its size
        ui.add(button)
    }).inner
}

/// A rounded panel that takes the full width.
pub fn card(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    let shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(160) };
    let edge = Stroke::new(1.0, Color32::from_white_alpha(12));
    egui::Frame::new().fill(PANEL).stroke(edge).shadow(shadow).corner_radius(12).inner_margin(14).outer_margin(egui::Margin { left: 0, right: 0, top: 0, bottom: 4 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        content(ui);
    });
}

/// An on/off switch. Returns true when clicked; the caller keeps the state.
pub fn switch(ui: &mut egui::Ui, on: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(52.0, 28.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, "Power"));
    let painter = ui.painter();
    painter.rect_filled(rect, 14.0, if on { ACCENT } else { CONTROL });
    if response.has_focus() {
        painter.rect_stroke(rect, 14.0, Stroke::new(2.0, Color32::WHITE), egui::StrokeKind::Outside);
    }
    let x = if on { rect.right() - 14.0 } else { rect.left() + 14.0 };
    painter.circle_filled(pos2(x, rect.center().y), 11.0, Color32::WHITE);
    response.clicked()
}

/// A sidebar entry: icon over name, on a blue block when chosen.
pub fn rail_item(ui: &mut egui::Ui, icon: &str, name: &str, chosen: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 68.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, chosen, name));
    let painter = ui.painter();
    if chosen {
        painter.rect_filled(rect, 0.0, ACCENT);
    } else if response.hovered() || response.has_focus() {
        painter.rect_filled(rect, 0.0, CONTROL);
    }
    painter.text(rect.center() - vec2(0.0, 10.0), egui::Align2::CENTER_CENTER, icon, egui::FontId::new(24.0, icons()), Color32::WHITE);
    painter.text(rect.center() + vec2(0.0, 19.0), egui::Align2::CENTER_CENTER, name, egui::FontId::proportional(12.0), Color32::WHITE);
    response.clicked()
}

/// An icon in a circle with its name underneath.
pub fn tile(ui: &mut egui::Ui, icon: &str, name: &str, chosen: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(76.0, 78.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, chosen, name));
    let centre = pos2(rect.center().x, rect.top() + 28.0);
    let fill = match (chosen, response.hovered() || response.has_focus()) {
        (true, _) => ACCENT,
        (false, true) => ui.visuals().widgets.hovered.bg_fill,
        (false, false) => CONTROL,
    };
    let painter = ui.painter();
    painter.circle_filled(centre, 25.0, fill);
    painter.text(centre, egui::Align2::CENTER_CENTER, icon, egui::FontId::new(26.0, icons()), Color32::WHITE);
    let colour = if chosen { Color32::WHITE } else { ui.visuals().weak_text_color() };
    painter.text(pos2(centre.x, rect.bottom() - 9.0), egui::Align2::CENTER_CENTER, name, egui::FontId::proportional(11.0), colour);
    response.clicked()
}

pub enum Track {
    /// colours from the low end to the high end
    Fade(Vec<Color32>),
    /// separate blocks, for small whole numbers
    Blocks,
}

/// Where along a track, 0 to 1, stands for which value.
fn value_at(fraction: f32, low: u16, high: u16) -> u16 {
    low + (fraction.clamp(0.0, 1.0) * f32::from(high - low)).round() as u16
}

/// "Title: value" over a track with a button at each end. Drag, click or use the arrow keys.
pub fn slider(ui: &mut egui::Ui, title: &str, value: &mut u16, low: u16, high: u16, track: Track, shown: impl Fn(u16) -> String) -> bool {
    let before = *value;
    *value = (*value).clamp(low, high);
    ui.add_space(8.0);
    ui.vertical_centered(|ui| ui.label(format!("{title}: {}", shown(*value))));
    ui.horizontal(|ui| {
        if round(ui, icon::MINUS, 28.0, false).on_hover_text(format!("Less {title}")).clicked() {
            *value = value.saturating_sub(1).max(low);
        }
        let width = (ui.available_width() - 36.0).max(40.0);
        let (rect, response) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click_and_drag());
        let inside = rect.shrink2(vec2(5.0, 0.0));
        if response.clicked() || response.drag_started() {
            response.request_focus();
        }
        if let Some(point) = response.interact_pointer_pos() {
            *value = value_at((point.x - inside.left()) / inside.width(), low, high);
        }
        if response.has_focus() {
            let arrows = egui::EventFilter { horizontal_arrows: true, ..Default::default() };
            ui.memory_mut(|m| m.set_focus_lock_filter(response.id, arrows));
            ui.input(|input| {
                if input.key_pressed(Key::ArrowLeft) { *value = value.saturating_sub(1).max(low) }
                if input.key_pressed(Key::ArrowRight) { *value = (*value + 1).min(high) }
            });
        }
        response.widget_info(|| egui::WidgetInfo::slider(true, f64::from(*value), title));

        let fraction = f32::from(*value - low) / f32::from((high - low).max(1));
        let painter = ui.painter();
        let bar = egui::Rect::from_center_size(rect.center(), vec2(rect.width(), 12.0));
        match track {
            Track::Fade(colours) => {
                let mut mesh = egui::Mesh::default();
                let step = bar.width() / (colours.len() - 1) as f32;
                for (index, colour) in colours.iter().enumerate() {
                    let x = bar.left() + step * index as f32;
                    mesh.colored_vertex(pos2(x, bar.top()), *colour);
                    mesh.colored_vertex(pos2(x, bar.bottom()), *colour);
                    if index > 0 {
                        let last = index as u32 * 2 + 1;
                        mesh.add_triangle(last - 3, last - 2, last - 1);
                        mesh.add_triangle(last - 2, last, last - 1);
                    }
                }
                painter.add(mesh);
            }
            Track::Blocks => {
                let count = usize::from(high - low).clamp(1, 10);
                let step = bar.width() / count as f32;
                for index in 0..count {
                    let block = egui::Rect::from_min_size(pos2(bar.left() + step * index as f32, bar.top()), vec2(step - 3.0, bar.height()));
                    let lit = (index as f32) < fraction * count as f32;
                    painter.rect_filled(block, 2.0, if lit { Color32::from_rgb(0x86, 0xdc, 0xf5) } else { CONTROL });
                }
            }
        }
        let knob = egui::Rect::from_center_size(pos2(inside.left() + inside.width() * fraction, rect.center().y), vec2(10.0, 24.0));
        let edge = if response.has_focus() { ACCENT } else { PANEL };
        painter.rect(knob, 5.0, Color32::WHITE, Stroke::new(1.5, edge), egui::StrokeKind::Outside);

        if round(ui, icon::PLUS, 28.0, false).on_hover_text(format!("More {title}")).clicked() {
            *value = (*value + 1).min(high);
        }
    });
    before != *value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_positions() {
        assert_eq!(value_at(-1.0, 25, 100), 25);
        assert_eq!(value_at(0.5, 0, 100), 50);
        assert_eq!(value_at(2.0, 1, 10), 10);
    }
}
