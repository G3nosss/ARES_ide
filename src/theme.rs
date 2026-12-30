use eframe::egui;

pub const BG_DEEP: egui::Color32 = egui::Color32::from_rgb(10, 12, 17);
pub const BG_PANEL: egui::Color32 = egui::Color32::from_rgb(14, 17, 24);
pub const BG_CARD: egui::Color32 = egui::Color32::from_rgb(20, 24, 33);
pub const BG_ELEVATED: egui::Color32 = egui::Color32::from_rgb(27, 33, 45);
pub const BORDER: egui::Color32 = egui::Color32::from_rgb(44, 52, 68);

pub const TEXT_PRIMARY: egui::Color32 = egui::Color32::from_rgb(228, 234, 245);
pub const TEXT_MUTED: egui::Color32 = egui::Color32::from_rgb(138, 148, 168);

pub const CYAN: egui::Color32 = egui::Color32::from_rgb(0, 229, 255);
pub const ARDUINO_TEAL: egui::Color32 = egui::Color32::from_rgb(0, 168, 173);
pub const ESP_RED: egui::Color32 = egui::Color32::from_rgb(235, 76, 66);
pub const STM_BLUE: egui::Color32 = egui::Color32::from_rgb(0, 160, 230);

pub const GREEN_OK: egui::Color32 = egui::Color32::from_rgb(0, 224, 130);
pub const AMBER_WARN: egui::Color32 = egui::Color32::from_rgb(255, 193, 7);
pub const RED_ERR: egui::Color32 = egui::Color32::from_rgb(255, 92, 92);

pub fn apply_base_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_PANEL;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = BG_DEEP;
    visuals.faint_bg_color = BG_ELEVATED;

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, BORDER);
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, TEXT_PRIMARY);

    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, BORDER);
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.rounding = egui::Rounding::same(5.0);

    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(36, 44, 59);
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, CYAN);
    visuals.widgets.hovered.rounding = egui::Rounding::same(5.0);

    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(22, 56, 70);
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, CYAN);

    visuals.selection.bg_fill = egui::Color32::from_rgba_unmultiplied(0, 229, 255, 55);
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, CYAN);

    ctx.set_visuals(visuals);
}

pub fn accent_button(ui: &mut egui::Ui, label: &str, color: egui::Color32) -> egui::Response {
    let text = egui::RichText::new(label)
        .color(egui::Color32::from_rgb(10, 14, 20))
        .strong();
    ui.add(
        egui::Button::new(text)
            .fill(color)
            .rounding(egui::Rounding::same(5.0)),
    )
}

pub fn status_dot(ui: &mut egui::Ui, color: egui::Color32, label: &str) {
    ui.label(
        egui::RichText::new(format!("● {label}"))
            .color(color)
            .small(),
    );
}
