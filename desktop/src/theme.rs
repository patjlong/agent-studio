use eframe::egui::{self, Color32, Stroke};
pub const INK: Color32 = Color32::from_rgb(14, 23, 28);
pub const PAPER: Color32 = Color32::from_rgb(21, 31, 36);
pub const SURFACE: Color32 = Color32::from_rgb(29, 43, 49);
pub const RAISED: Color32 = Color32::from_rgb(37, 53, 59);
pub const LINE: Color32 = Color32::from_rgb(58, 79, 84);
pub const TEXT: Color32 = Color32::from_rgb(239, 241, 230);
pub const MUTED: Color32 = Color32::from_rgb(164, 186, 187);
pub const SAGE: Color32 = Color32::from_rgb(187, 220, 156);
pub const CORAL: Color32 = Color32::from_rgb(239, 173, 137);
pub const SKY: Color32 = Color32::from_rgb(137, 203, 218);
pub const ROSE: Color32 = Color32::from_rgb(219, 170, 198);
pub const GOLD: Color32 = Color32::from_rgb(232, 204, 135);
pub const ERROR: Color32 = Color32::from_rgb(255, 159, 150);
pub const ACCENTS: [&str; 5] = ["sage", "coral", "sky", "rose", "gold"];
pub fn accent(name: &str) -> Color32 {
    match name {
        "coral" => CORAL,
        "sky" => SKY,
        "rose" => ROSE,
        "gold" => GOLD,
        _ => SAGE,
    }
}
pub fn install(ctx: &egui::Context) {
    let mut style = egui::Style {
        visuals: egui::Visuals::dark(),
        ..Default::default()
    };
    style.visuals.panel_fill = PAPER;
    style.visuals.window_fill = SURFACE;
    style.visuals.extreme_bg_color = INK;
    style.visuals.faint_bg_color = SURFACE;
    style.visuals.override_text_color = Some(TEXT);
    style.visuals.selection.bg_fill = RAISED;
    style.visuals.selection.stroke = Stroke::new(1.5, SAGE);
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    style.visuals.widgets.inactive.bg_fill = RAISED;
    style.visuals.widgets.inactive.weak_bg_fill = SURFACE;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, LINE);
    style.visuals.widgets.hovered.bg_fill = LINE;
    style.visuals.widgets.hovered.weak_bg_fill = RAISED;
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, SAGE);
    style.visuals.widgets.active.bg_fill = LINE;
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.5, SAGE);
    style.spacing.item_spacing = egui::vec2(10.0, 10.0);
    style.spacing.button_padding = egui::vec2(13.0, 9.0);
    style.spacing.interact_size = egui::vec2(40.0, 34.0);
    style
        .text_styles
        .insert(egui::TextStyle::Heading, egui::FontId::proportional(26.0));
    style
        .text_styles
        .insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
    style
        .text_styles
        .insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
    style
        .text_styles
        .insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
    ctx.set_global_style(style);
}
pub fn frame() -> egui::Frame {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(12)
        .inner_margin(18)
}
pub fn muted(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.label(egui::RichText::new(text).color(MUTED));
}
pub fn badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    ui.label(
        egui::RichText::new(text.replace('_', " "))
            .size(12.0)
            .color(color),
    );
}
