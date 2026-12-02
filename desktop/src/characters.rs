//! Original vector crew characters. No remote assets or generated activity.
use crate::theme;
use eframe::egui::{self, Color32, Painter, Pos2, Rect, Shape, Stroke};
pub const CHARACTERS: [&str; 6] = ["fox", "owl", "robot", "bear", "cat", "rabbit"];
pub fn paint(p: &Painter, rect: Rect, kind: &str, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let pos = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
    p.circle_filled(c, s * 0.48, theme::INK);
    p.circle_stroke(c, s * 0.47, Stroke::new(1.0, color.gamma_multiply(0.45)));
    p.rect_filled(
        Rect::from_min_max(pos(-0.26, 0.20), pos(0.26, 0.43)),
        s * 0.10,
        color.gamma_multiply(0.65),
    );
    let face = Rect::from_min_max(pos(-0.29, -0.25), pos(0.29, 0.28));
    match kind {
        "rabbit" => {
            p.add(Shape::ellipse_filled(
                pos(-0.16, -0.30),
                egui::vec2(s * 0.085, s * 0.19),
                color,
            ));
            p.add(Shape::ellipse_filled(
                pos(0.16, -0.30),
                egui::vec2(s * 0.085, s * 0.19),
                color,
            ));
        }
        "bear" => {
            p.circle_filled(pos(-0.25, -0.23), s * 0.12, color);
            p.circle_filled(pos(0.25, -0.23), s * 0.12, color);
        }
        "robot" => {
            p.line_segment([pos(0.0, -0.25), pos(0.0, -0.40)], Stroke::new(2.0, color));
            p.circle_filled(pos(0.0, -0.40), s * 0.045, theme::CORAL);
            p.rect_filled(
                Rect::from_min_max(pos(-0.37, -0.10), pos(-0.25, 0.10)),
                s * 0.035,
                color,
            );
            p.rect_filled(
                Rect::from_min_max(pos(0.25, -0.10), pos(0.37, 0.10)),
                s * 0.035,
                color,
            );
        }
        "owl" => {
            p.add(Shape::convex_polygon(
                vec![pos(-0.29, -0.10), pos(-0.30, -0.35), pos(-0.07, -0.21)],
                color,
                Stroke::NONE,
            ));
            p.add(Shape::convex_polygon(
                vec![pos(0.29, -0.10), pos(0.30, -0.35), pos(0.07, -0.21)],
                color,
                Stroke::NONE,
            ));
        }
        _ => {
            p.add(Shape::convex_polygon(
                vec![pos(-0.27, -0.03), pos(-0.31, -0.36), pos(-0.06, -0.21)],
                color,
                Stroke::NONE,
            ));
            p.add(Shape::convex_polygon(
                vec![pos(0.27, -0.03), pos(0.31, -0.36), pos(0.06, -0.21)],
                color,
                Stroke::NONE,
            ));
        }
    }
    p.rect_filled(
        face,
        if kind == "robot" { s * 0.08 } else { s * 0.22 },
        color,
    );
    if kind == "fox" {
        p.add(Shape::convex_polygon(
            vec![
                pos(-0.25, 0.03),
                pos(0.0, 0.23),
                pos(0.25, 0.03),
                pos(0.0, 0.12),
            ],
            theme::TEXT,
            Stroke::NONE,
        ));
    }
    if kind == "owl" {
        for x in [-0.13, 0.13] {
            p.circle_filled(pos(x, -0.015), s * 0.13, theme::TEXT);
        }
    }
    if kind == "robot" {
        p.rect_filled(
            Rect::from_min_max(pos(-0.23, -0.12), pos(0.23, 0.09)),
            s * 0.07,
            theme::INK,
        );
    }
    for x in [-0.12, 0.12] {
        p.circle_filled(
            pos(x, -0.025),
            s * 0.035,
            if kind == "robot" {
                theme::SAGE
            } else {
                theme::INK
            },
        );
        p.circle_filled(pos(x - 0.012, -0.04), s * 0.009, theme::TEXT);
    }
    p.line_segment(
        [pos(-0.055, 0.12), pos(0.0, 0.145)],
        Stroke::new(s * 0.022, theme::INK),
    );
    p.line_segment(
        [pos(0.0, 0.145), pos(0.055, 0.12)],
        Stroke::new(s * 0.022, theme::INK),
    );
    p.circle_filled(pos(0.20, 0.31), s * 0.035, theme::GOLD);
}
pub fn avatar(ui: &mut egui::Ui, size: f32, kind: &str, accent: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    paint(ui.painter(), rect, kind, theme::accent(accent));
}
