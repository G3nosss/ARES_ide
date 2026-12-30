use crate::theme;
use eframe::egui;
use std::time::Duration;

pub struct LoginScreen {
    username: String,
    password: String,
    show_password: bool,
    error: Option<String>,
}

impl LoginScreen {
    pub fn new() -> Self {
        let saved = crate::profile::load_profile();
        let initial_user = if saved.username.trim().is_empty() {
            String::from("ar3s@ares.local")
        } else {
            saved.username
        };

        Self {
            username: initial_user,
            password: String::new(),
            show_password: false,
            error: None,
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Option<String> {
        let mut logged_in: Option<String> = None;
        ctx.request_repaint_after(Duration::from_millis(16));

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(egui::Color32::from_rgb(6, 11, 18)))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let time = ui.input(|i| i.time);

                // 1. Full-bleed 3D glowing PCB background
                egui::Image::new(egui::include_image!("../../assets/login_bg.png"))
                    .maintain_aspect_ratio(false)
                    .tint(egui::Color32::from_rgba_unmultiplied(255, 255, 255, 235))
                    .paint_at(ui, rect);

                // Subtle dark vignette so the center glass card pops
                ui.painter().rect_filled(
                    rect,
                    egui::Rounding::ZERO,
                    egui::Color32::from_rgba_unmultiplied(4, 9, 16, 75),
                );
                // Live wire current pulses flowing along the PCB traces
draw_live_wire_pulses(ui.painter(), rect, time);
                // 2. Centered Glassmorphism Login Card
                let card_w = 400.0_f32;
                let card_h = 440.0_f32;
                let card_rect =
                    egui::Rect::from_center_size(rect.center(), egui::vec2(card_w, card_h));

                draw_reference_glass_card(ui.painter(), card_rect, time);

                let inner_rect = card_rect.shrink2(egui::vec2(34.0, 28.0));
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(inner_rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );

                // Header: Chip logo + ARES IDE title side-by-side
                child.add_space(6.0);
                child.horizontal(|ui| {
                    ui.add_space(18.0);
                    let (icon_rect, _) =
                        ui.allocate_exact_size(egui::vec2(46.0, 46.0), egui::Sense::hover());
                    draw_chip_logo(ui.painter(), icon_rect, time);
                    ui.add_space(10.0);
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new("ARES IDE")
                                .size(28.0)
                                .strong()
                                .color(egui::Color32::from_rgb(135, 235, 255)),
                        );
                        ui.label(
                            egui::RichText::new("EMBEDDED HARDWARE SUITE  •  v2.0")
                                .size(10.5)
                                .color(egui::Color32::from_rgb(150, 175, 195)),
                        );
                    });
                });

                child.add_space(26.0);

                // Username field
                child.label(
                    egui::RichText::new("Username or Email")
                        .size(12.5)
                        .color(egui::Color32::from_rgb(190, 208, 224)),
                );
                child.add_space(5.0);
                child.add(
                    egui::TextEdit::singleline(&mut self.username)
                        .hint_text("ar3s@ares.local")
                        .desired_width(f32::INFINITY)
                        .margin(egui::Margin::symmetric(12.0, 10.0)),
                );

                child.add_space(16.0);

                // Password field + Show toggle
                child.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Password")
                            .size(12.5)
                            .color(egui::Color32::from_rgb(190, 208, 224)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.checkbox(&mut self.show_password, "Show");
                    });
                });
                child.add_space(5.0);
                let pass_resp = child.add(
                    egui::TextEdit::singleline(&mut self.password)
                        .password(!self.show_password)
                        .hint_text("Enter password")
                        .desired_width(f32::INFINITY)
                        .margin(egui::Margin::symmetric(12.0, 10.0)),
                );

                if let Some(err) = &self.error {
                    child.add_space(6.0);
                    child.label(egui::RichText::new(err).small().color(theme::RED_ERR));
                }

                child.add_space(22.0);

                let enter_pressed =
                    pass_resp.lost_focus() && child.input(|i| i.key_pressed(egui::Key::Enter));

                // Glowing Cyan SIGN IN button with circuit traces
                let sign_in = draw_circuit_sign_in_button(&mut child, time);

                if sign_in || enter_pressed {
                    if self.username.trim().is_empty() || self.password.trim().is_empty() {
                        self.error = Some(String::from(
                            "Enter username and password, or continue offline.",
                        ));
                    } else {
                        self.error = None;
                        let name = self.username.trim().to_string();
                        let mut prof = crate::profile::load_profile();
                        prof.username = name.clone();
                        let _ = crate::profile::save_profile(&prof);
                        crate::profile::send_login_analytics_async(&prof, "login");
                        logged_in = Some(name);
                    }
                }

                child.add_space(10.0);

                // Frosted CONTINUE OFFLINE button
                let offline_clicked = child
                    .vertical_centered_justified(|ui| {
                        ui.add(
                            egui::Button::new(
                                egui::RichText::new("CONTINUE OFFLINE")
                                    .size(13.0)
                                    .strong()
                                    .color(egui::Color32::from_rgb(220, 232, 245)),
                            )
                            .fill(egui::Color32::from_rgba_unmultiplied(36, 48, 66, 170))
                            .stroke(egui::Stroke::new(
                                1.0_f32,
                                egui::Color32::from_rgba_unmultiplied(120, 155, 185, 110),
                            ))
                            .rounding(egui::Rounding::same(8.0))
                            .min_size(egui::vec2(0.0, 38.0)),
                        )
                    })
                    .inner
                    .clicked();

                if offline_clicked {
                    let name = if self.username.trim().is_empty() {
                        String::from("ar3s")
                    } else {
                        self.username.trim().to_string()
                    };
                    let mut prof = crate::profile::load_profile();
                    prof.username = name.clone();
                    let _ = crate::profile::save_profile(&prof);
                    logged_in = Some(name);
                }

                child.add_space(20.0);
                child.vertical_centered(|ui| {
                    ui.label(
                        egui::RichText::new("SECURED HARDWARE DEPLOYMENT  •  LOCAL ENGINE READY")
                            .size(9.5)
                            .color(egui::Color32::from_rgb(120, 148, 172)),
                    );
                });
            });

        logged_in
    }
}

fn draw_reference_glass_card(painter: &egui::Painter, rect: egui::Rect, time: f64) {
    let rounding = egui::Rounding::same(16.0);
    let pulse = ((time * 1.6).sin() * 0.5 + 0.5) as f32;

    // Soft outer cyan glow
    painter.rect_filled(
        rect.expand(6.0),
        egui::Rounding::same(20.0),
        egui::Color32::from_rgba_unmultiplied(0, 200, 245, (14.0 + pulse * 10.0) as u8),
    );

    // Dense frosted dark-navy glass (less translucent so PCB traces don't bleed through)
    painter.rect_filled(
        rect,
        rounding,
        egui::Color32::from_rgba_unmultiplied(10, 18, 30, 242),
    );

    // Top & bottom glowing edge highlights
    let top_glow = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 60.0, rect.top()),
        egui::pos2(rect.right() - 60.0, rect.top() + 2.5),
    );
    painter.rect_filled(
        top_glow,
        egui::Rounding::same(2.0),
        egui::Color32::from_rgba_unmultiplied(140, 245, 255, 160),
    );

    // Crisp outer glass border
    painter.rect_stroke(
        rect,
        rounding,
        egui::Stroke::new(
            1.2_f32,
            egui::Color32::from_rgba_unmultiplied(110, 220, 255, 145),
        ),
    );

    // Corner decorative PCB trace lines inside the glass card (top-right & bottom-left)
    let trace_col = egui::Color32::from_rgba_unmultiplied(80, 210, 245, 95);
    let tr = rect.right_top();
    painter.add(egui::Shape::line(
        vec![
            egui::pos2(tr.x - 110.0, tr.y + 12.0),
            egui::pos2(tr.x - 24.0, tr.y + 12.0),
            egui::pos2(tr.x - 12.0, tr.y + 24.0),
            egui::pos2(tr.x - 12.0, tr.y + 105.0),
        ],
        egui::Stroke::new(1.0_f32, trace_col),
    ));
    painter.circle_stroke(
        egui::pos2(tr.x - 110.0, tr.y + 12.0),
        2.5_f32,
        egui::Stroke::new(1.0_f32, trace_col),
    );

    let bl = rect.left_bottom();
    painter.add(egui::Shape::line(
        vec![
            egui::pos2(bl.x + 12.0, bl.y - 100.0),
            egui::pos2(bl.x + 12.0, bl.y - 24.0),
            egui::pos2(bl.x + 24.0, bl.y - 12.0),
            egui::pos2(bl.x + 110.0, bl.y - 12.0),
        ],
        egui::Stroke::new(1.0_f32, trace_col),
    ));
    painter.circle_stroke(
        egui::pos2(bl.x + 110.0, bl.y - 12.0),
        2.5_f32,
        egui::Stroke::new(1.0_f32, trace_col),
    );
}

fn draw_circuit_sign_in_button(ui: &mut egui::Ui, time: f64) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 40.0), egui::Sense::click());
    let hovered = resp.hovered();
    let pulse = ((time * 2.4).sin() * 0.5 + 0.5) as f32;
    let painter = ui.painter();

    // Outer button glow
    painter.rect_filled(
        rect.expand(if hovered { 3.5 } else { 2.0 }),
        egui::Rounding::same(10.0),
        egui::Color32::from_rgba_unmultiplied(0, 225, 255, if hovered { 65 } else { 35 }),
    );

    // Translucent cyan fill
    painter.rect_filled(
        rect,
        egui::Rounding::same(8.0),
        if hovered {
            egui::Color32::from_rgba_unmultiplied(24, 150, 185, 220)
        } else {
            egui::Color32::from_rgba_unmultiplied(18, 118, 152, 200)
        },
    );
    painter.rect_stroke(
        rect,
        egui::Rounding::same(8.0),
        egui::Stroke::new(1.4_f32, egui::Color32::from_rgb(100, 240, 255)),
    );

    // Left & right circuit-trace accents inside the button
    let line_col = egui::Color32::from_rgba_unmultiplied(160, 248, 255, (140.0 + pulse * 90.0) as u8);
    let cy = rect.center().y;
    painter.line_segment(
        [egui::pos2(rect.left() + 14.0, cy), egui::pos2(rect.left() + 82.0, cy)],
        egui::Stroke::new(1.2_f32, line_col),
    );
    painter.circle_filled(egui::pos2(rect.left() + 82.0, cy), 2.5_f32, line_col);

    painter.line_segment(
        [egui::pos2(rect.right() - 82.0, cy), egui::pos2(rect.right() - 14.0, cy)],
        egui::Stroke::new(1.2_f32, line_col),
    );
    painter.circle_filled(egui::pos2(rect.right() - 82.0, cy), 2.5_f32, line_col);

    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "SIGN IN",
        egui::FontId::proportional(14.0),
        egui::Color32::WHITE,
    );

    resp.clicked()
}

fn draw_chip_logo(painter: &egui::Painter, rect: egui::Rect, time: f64) {
    let c = rect.center();
    let core = egui::Rect::from_center_size(c, egui::vec2(26.0, 26.0));
    let glow_a = (165.0 + ((time * 2.4).sin() * 0.5 + 0.5) * 85.0) as u8;
    let cyan = egui::Color32::from_rgba_unmultiplied(110, 238, 255, glow_a);

    painter.rect_filled(
        core,
        egui::Rounding::same(4.0),
        egui::Color32::from_rgba_unmultiplied(10, 36, 56, 235),
    );
    painter.rect_stroke(core, egui::Rounding::same(4.0), egui::Stroke::new(1.6_f32, cyan));
    painter.rect_stroke(
        core.shrink(6.0),
        egui::Rounding::same(2.0),
        egui::Stroke::new(1.2_f32, cyan),
    );

    for offset in [-7.0_f32, 0.0, 7.0] {
        painter.line_segment(
            [egui::pos2(c.x + offset, core.top()), egui::pos2(c.x + offset, core.top() - 7.0)],
            egui::Stroke::new(1.4_f32, cyan),
        );
        painter.line_segment(
            [egui::pos2(c.x + offset, core.bottom()), egui::pos2(c.x + offset, core.bottom() + 7.0)],
            egui::Stroke::new(1.4_f32, cyan),
        );
        painter.line_segment(
            [egui::pos2(core.left(), c.y + offset), egui::pos2(core.left() - 7.0, c.y + offset)],
            egui::Stroke::new(1.4_f32, cyan),
        );
        painter.line_segment(
            [egui::pos2(core.right(), c.y + offset), egui::pos2(core.right() + 7.0, c.y + offset)],
            egui::Stroke::new(1.4_f32, cyan),
        );
    }
}
/// Draws glowing cyan current pulses flowing along the actual PCB traces in `login_bg.png`,
/// splitting (bifurcating) into two branches at trace junctions with no synthetic lines drawn.
fn draw_live_wire_pulses(painter: &egui::Painter, rect: egui::Rect, time: f64) {
    // Each entry: (trunk_path, branch_a, branch_b, speed_px_per_sec, phase_offset)
    // Coordinates are normalized (0.0..1.0) to match the glowing traces in login_bg.png.
    type TraceTree = (
        &'static [(f32, f32)],
        &'static [(f32, f32)],
        &'static [(f32, f32)],
        f32,
        f32,
    );

    let trees: &[TraceTree] = &[
        // Top-left board traces -> splits into upper header & left chip
        (
            &[(0.24, 0.34), (0.29, 0.39), (0.33, 0.43)],
            &[(0.33, 0.43), (0.38, 0.38), (0.43, 0.33)],
            &[(0.33, 0.43), (0.30, 0.50), (0.26, 0.55)],
            95.0,
            0.0,
        ),
        // Bottom-left incoming traces -> splits toward lower pins & center MCU
        (
            &[(0.18, 0.69), (0.24, 0.64), (0.29, 0.60)],
            &[(0.29, 0.60), (0.35, 0.65), (0.41, 0.71)],
            &[(0.29, 0.60), (0.35, 0.56), (0.40, 0.52)],
            110.0,
            1.4,
        ),
        // Bottom-left outer lead -> splits along bottom edge
        (
            &[(0.29, 0.85), (0.27, 0.79), (0.32, 0.74)],
            &[(0.32, 0.74), (0.38, 0.79), (0.44, 0.84)],
            &[(0.32, 0.74), (0.37, 0.69), (0.41, 0.65)],
            85.0,
            2.6,
        ),
        // Top-right traces -> splits from MCU out to top-right edge & right chip
        (
            &[(0.59, 0.41), (0.64, 0.37), (0.69, 0.33)],
            &[(0.69, 0.33), (0.73, 0.29), (0.73, 0.24)],
            &[(0.69, 0.33), (0.75, 0.37), (0.81, 0.42)],
            105.0,
            0.7,
        ),
        // Right-side traces -> splits toward right pin headers & bottom-right edge
        (
            &[(0.60, 0.52), (0.66, 0.56), (0.71, 0.52)],
            &[(0.71, 0.52), (0.77, 0.47), (0.83, 0.45)],
            &[(0.71, 0.52), (0.76, 0.58), (0.76, 0.65)],
            100.0,
            2.0,
        ),
    ];

    let to_pos = |pts: &[(f32, f32)]| -> Vec<egui::Pos2> {
        pts.iter()
            .map(|(nx, ny)| {
                egui::pos2(
                    rect.left() + nx * rect.width(),
                    rect.top() + ny * rect.height(),
                )
            })
            .collect()
    };

    for (trunk_n, br_a_n, br_b_n, speed, phase) in trees {
        let trunk = to_pos(trunk_n);
        let br_a = to_pos(br_a_n);
        let br_b = to_pos(br_b_n);

        let len_trunk = polyline_length(&trunk);
        let len_branch = polyline_length(&br_a).max(polyline_length(&br_b));
        let cycle = len_trunk + len_branch + 140.0;
        let travel = ((time as f32 * *speed + *phase * 110.0) % cycle) - 40.0;

        if travel <= len_trunk {
            draw_pulse_on_path(painter, &trunk, travel);
        } else {
            // Bifurcated: both child branches light up simultaneously from the junction
            let branch_dist = travel - len_trunk;
            draw_pulse_on_path(painter, &br_a, branch_dist);
            draw_pulse_on_path(painter, &br_b, branch_dist);
        }
    }
}

fn draw_pulse_on_path(painter: &egui::Painter, pts: &[egui::Pos2], dist: f32) {
    let total = polyline_length(pts);
    if dist < -30.0 || dist > total + 45.0 {
        return;
    }

    // Soft glowing tail
    for i in 1..=6 {
        let d = dist - (i as f32) * 7.0;
        if let Some(p) = point_along_polyline(pts, d) {
            let alpha = (130_u8).saturating_sub((i as u8) * 19);
            painter.circle_filled(
                p,
                3.2_f32 - (i as f32) * 0.35,
                egui::Color32::from_rgba_unmultiplied(0, 235, 255, alpha),
            );
        }
    }

    // Bright leading electron head
    if let Some(head) = point_along_polyline(pts, dist) {
        painter.circle_filled(
            head,
            7.5_f32,
            egui::Color32::from_rgba_unmultiplied(0, 235, 255, 65),
        );
        painter.circle_filled(head, 2.5_f32, egui::Color32::from_rgb(215, 253, 255));
    }
}

fn polyline_length(pts: &[egui::Pos2]) -> f32 {
    pts.windows(2).map(|w| w[0].distance(w[1])).sum()
}

fn point_along_polyline(pts: &[egui::Pos2], dist: f32) -> Option<egui::Pos2> {
    if dist < 0.0 || pts.len() < 2 {
        return None;
    }
    let mut rem = dist;
    for w in pts.windows(2) {
        let seg = w[0].distance(w[1]);
        if rem <= seg && seg > 0.0001 {
            let t = rem / seg;
            return Some(egui::pos2(
                w[0].x + (w[1].x - w[0].x) * t,
                w[0].y + (w[1].y - w[0].y) * t,
            ));
        }
        rem -= seg;
    }
    None
}