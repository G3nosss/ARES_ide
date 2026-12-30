use crate::backend::WorkspaceKind;
use crate::theme;
use eframe::egui;
use std::time::Duration;

pub enum HubAction {
    Launch(WorkspaceKind, bool),
    SignOut,
}

#[derive(Clone, Copy)]
enum BoardArt {
    Arduino,
    Esp32,
    Stm32,
}

pub struct HubScreen {
    open_in_new_window: bool,
    pub status_msg: Option<String>,
    show_first_run: bool,
}

impl HubScreen {
    pub fn new() -> Self {
        Self {
            open_in_new_window: true,
            status_msg: None,
            show_first_run: crate::profile::load_profile().first_run,
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, username: &str) -> Option<HubAction> {
        let mut action: Option<HubAction> = None;
        ctx.request_repaint_after(Duration::from_millis(16));

        // 1. Reference Top Bar
        egui::TopBottomPanel::top("hub_top_bar")
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(10, 16, 26))
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        egui::Color32::from_rgba_unmultiplied(55, 85, 115, 90),
                    ))
                    .inner_margin(egui::Margin::symmetric(20.0, 10.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    // Geometric ARES hexagonal badge
                    let (logo_rect, _) =
                        ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::hover());
                    draw_ares_hex_logo(ui.painter(), logo_rect);
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new("ARES IDE")
                            .strong()
                            .size(18.0)
                            .color(egui::Color32::WHITE),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Sign Out pill
                        let sign_out = ui.add(
                            egui::Button::new(
                                egui::RichText::new("Sign Out")
                                    .size(12.5)
                                    .color(egui::Color32::from_rgb(215, 228, 240)),
                            )
                            .fill(egui::Color32::from_rgb(22, 32, 46))
                            .stroke(egui::Stroke::new(
                                1.0_f32,
                                egui::Color32::from_rgba_unmultiplied(90, 120, 150, 110),
                            ))
                            .rounding(egui::Rounding::same(6.0))
                            .min_size(egui::vec2(74.0, 28.0)),
                        );
                        if sign_out.clicked() {
                            action = Some(HubAction::SignOut);
                        }

                        ui.add_space(8.0);

                        // User pill
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgb(22, 32, 46))
                            .stroke(egui::Stroke::new(
                                1.0_f32,
                                egui::Color32::from_rgba_unmultiplied(90, 120, 150, 110),
                            ))
                            .rounding(egui::Rounding::same(6.0))
                            .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new(format!("User: {username}"))
                                        .size(12.5)
                                        .color(egui::Color32::from_rgb(215, 228, 240)),
                                );
                            });

                        ui.add_space(12.0);
                        ui.separator();
                        ui.add_space(12.0);

                        // Local Engine Ready green pill
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgba_unmultiplied(16, 56, 42, 210))
                            .stroke(egui::Stroke::new(
                                1.0_f32,
                                egui::Color32::from_rgba_unmultiplied(45, 195, 115, 150),
                            ))
                            .rounding(egui::Rounding::same(6.0))
                            .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (dot_r, _) = ui.allocate_exact_size(
                                        egui::vec2(8.0, 8.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().circle_filled(
                                        dot_r.center(),
                                        4.0,
                                        egui::Color32::from_rgb(55, 230, 130),
                                    );
                                    ui.label(
                                        egui::RichText::new("LOCAL ENGINE READY")
                                            .size(11.0)
                                            .strong()
                                            .color(egui::Color32::from_rgb(90, 235, 150)),
                                    );
                                });
                            });
                    });
                });
            });

        // 2. Main Hub Canvas
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(7, 12, 20))
                    .inner_margin(egui::Margin::symmetric(40.0, 20.0)),
            )
            .show(ctx, |ui| {
                let bg_rect = ui.max_rect();
                let time = ui.input(|i| i.time);
                draw_hub_backdrop(ui.painter(), bg_rect);

                ui.vertical_centered(|ui| {
                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new("WHAT ARE WE WORKING ON TODAY?")
                            .size(30.0)
                            .strong()
                            .color(egui::Color32::WHITE),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(
                            "Select hardware platform to launch dedicated workspace environment",
                        )
                        .size(13.5)
                        .color(egui::Color32::from_rgb(145, 168, 192)),
                    );
                });

                ui.add_space(26.0);

                // 3. Three Platform Cards
                ui.columns(3, |cols| {
                    if draw_platform_card(
                        &mut cols[0],
                        "arduino_card",
                        BoardArt::Arduino,
                        "ARDUINO",
                        egui::Color32::from_rgb(0, 215, 205),
                        &[
                            "Verify & Upload (arduino-cli)",
                            "Uno, Nano, Mega, R4 WiFi, Mark 4",
                            "Boards & Library Manager",
                            "Live Serial Monitor & Plotter",
                        ],
                        "Launch Arduino Workspace",
                        time,
                    ) {
                        action = Some(HubAction::Launch(
                            WorkspaceKind::Arduino,
                            self.open_in_new_window,
                        ));
                    }

                    if draw_platform_card(
                        &mut cols[1],
                        "esp_card",
                        BoardArt::Esp32,
                        "ESP-IDF",
                        egui::Color32::from_rgb(245, 115, 50),
                        &[
                            "VS Code ESP-IDF Style Layout",
                            "Interactive sdkconfig & Component Config",
                            "Build, Flash, Monitor & Telemetry",
                            "ESP32, ESP32-S3, ESP32-C3, ESP32-C6",
                        ],
                        "Launch ESP-IDF Studio",
                        time,
                    ) {
                        action = Some(HubAction::Launch(
                            WorkspaceKind::Esp,
                            self.open_in_new_window,
                        ));
                    }

                    if draw_platform_card(
                        &mut cols[2],
                        "stm_card",
                        BoardArt::Stm32,
                        "STM32",
                        egui::Color32::from_rgb(55, 145, 255),
                        &[
                            "ST-LINK (SWD/JTAG), UART & DFU",
                            "Interactive Hex & ASCII Memory Viewer",
                            "Flash, Erase & Sector Verification",
                            "Option Bytes & Hardware Diagnostics",
                        ],
                        "Launch STM32 Cube Workspace",
                        time,
                    ) {
                        action = Some(HubAction::Launch(
                            WorkspaceKind::Stm,
                            self.open_in_new_window,
                        ));
                    }
                });

                ui.add_space(22.0);
                ui.vertical_centered(|ui| {
                    ui.checkbox(
                        &mut self.open_in_new_window,
                        egui::RichText::new("Open workspace in a separate OS window")
                            .size(13.0)
                            .color(egui::Color32::from_rgb(195, 210, 225)),
                    );
                    if let Some(msg) = &self.status_msg {
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(msg).color(theme::CYAN).small());
                    } else {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(
                                "Native Rust Engine  •  Hardware-Accelerated UI  •  Offline Ready",
                            )
                            .size(11.0)
                            .color(egui::Color32::from_rgb(100, 122, 146)),
                        );
                    }
                });
            });

        if self.show_first_run {
            egui::Window::new("Welcome to ARES IDE")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .frame(
                    egui::Frame::window(&ctx.style())
                        .fill(theme::BG_CARD)
                        .stroke(egui::Stroke::new(1.5_f32, theme::CYAN))
                        .inner_margin(egui::Margin::same(20.0)),
                )
                .show(ctx, |ui| {
                    ui.set_max_width(400.0);
                    ui.label(
                        egui::RichText::new(format!("Welcome, {username}!"))
                            .size(18.0)
                            .strong()
                            .color(theme::CYAN),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(
                            "Toolchains (Arduino, ESP-IDF, STM32) download on demand only when you open a workspace.",
                        )
                        .color(theme::TEXT_PRIMARY),
                    );
                    ui.add_space(16.0);
                    ui.vertical_centered(|ui| {
                        if theme::accent_button(ui, "Get Started", theme::CYAN).clicked() {
                            self.show_first_run = false;
                            let mut prof = crate::profile::load_profile();
                            prof.first_run = false;
                            let _ = crate::profile::save_profile(&prof);
                        }
                    });
                });
        }

        action
    }
}

fn draw_ares_hex_logo(painter: &egui::Painter, rect: egui::Rect) {
    let c = rect.center();
    let r = rect.width() * 0.45;
    let cyan = egui::Color32::from_rgb(0, 225, 255);
    let mut pts = Vec::with_capacity(6);
    for i in 0..6 {
        let angle = std::f32::consts::FRAC_PI_3 * (i as f32) - std::f32::consts::FRAC_PI_2;
        pts.push(egui::pos2(c.x + r * angle.cos(), c.y + r * angle.sin()));
    }
    painter.add(egui::Shape::closed_line(pts, egui::Stroke::new(1.8_f32, cyan)));
    painter.line_segment(
        [egui::pos2(c.x, c.y - r * 0.55), egui::pos2(c.x - r * 0.45, c.y + r * 0.45)],
        egui::Stroke::new(1.6_f32, cyan),
    );
    painter.line_segment(
        [egui::pos2(c.x, c.y - r * 0.55), egui::pos2(c.x + r * 0.45, c.y + r * 0.45)],
        egui::Stroke::new(1.6_f32, cyan),
    );
}

fn draw_hub_backdrop(painter: &egui::Painter, rect: egui::Rect) {
    let step = 46.0_f32;
    let grid_col = egui::Color32::from_rgba_unmultiplied(22, 46, 70, 50);
    let mut x = rect.left();
    while x <= rect.right() {
        painter.line_segment(
            [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
            egui::Stroke::new(1.0_f32, grid_col),
        );
        x += step;
    }
    let mut y = rect.top();
    while y <= rect.bottom() {
        painter.line_segment(
            [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
            egui::Stroke::new(1.0_f32, grid_col),
        );
        y += step;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_platform_card(
    ui: &mut egui::Ui,
    id: &str,
    art: BoardArt,
    title: &str,
    accent: egui::Color32,
    bullets: &[&str],
    button_label: &str,
    time: f64,
) -> bool {
    let mut triggered = false;
    let card_id = ui.id().with(id);
    let press_id = card_id.with("pressed");

    let was_hovered = ui
        .ctx()
        .memory(|m| m.data.get_temp::<bool>(card_id).unwrap_or(false));
    let was_pressed = ui
        .ctx()
        .memory(|m| m.data.get_temp::<bool>(press_id).unwrap_or(false));

    // Smooth hover zoom & click compression
    let hover_t = ui.ctx().animate_bool_with_time(card_id, was_hovered, 0.16);
    let press_t = ui.ctx().animate_bool_with_time(press_id, was_pressed, 0.08);
    let zoom_px = hover_t * 5.0 - press_t * 3.0;

    let side_pad = 10.0_f32;
    let overhang_top = 48.0_f32; // Space for the 3D board to pop above the card edge
    let card_h = 335.0_f32;
    let avail_w = (ui.available_width() - side_pad * 2.0).max(210.0);

    let (slot_rect, _) = ui.allocate_exact_size(
        egui::vec2(avail_w + side_pad * 2.0, card_h + overhang_top),
        egui::Sense::hover(),
    );

    let base_card = egui::Rect::from_min_max(
        egui::pos2(slot_rect.left() + side_pad, slot_rect.top() + overhang_top),
        egui::pos2(slot_rect.right() - side_pad, slot_rect.bottom()),
    );
    let card_rect = base_card.expand(zoom_px);
    let rounding = egui::Rounding::same(16.0);
    let painter = ui.painter();

    // 1. Ambient outer glow halo
    let outer_alpha = (18.0 + hover_t * 28.0) as u8;
    let inner_alpha = (30.0 + hover_t * 42.0) as u8;
    painter.rect_filled(
        card_rect.expand(7.0),
        egui::Rounding::same(22.0),
        egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), outer_alpha),
    );
    painter.rect_filled(
        card_rect.expand(2.5),
        egui::Rounding::same(18.0),
        egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), inner_alpha),
    );

    // 2. Dark translucent glass card body
    painter.rect_filled(
        card_rect,
        rounding,
        egui::Color32::from_rgba_unmultiplied(12, 20, 32, 232),
    );
    painter.rect_stroke(
        card_rect,
        rounding,
        egui::Stroke::new(
            1.4_f32 + hover_t * 0.9_f32,
            egui::Color32::from_rgba_unmultiplied(
                accent.r(),
                accent.g(),
                accent.b(),
                (165.0 + hover_t * 90.0) as u8,
            ),
        ),
    );

    // 3. Decorative PCB traces radiating inside the top of the card
    draw_card_traces(painter, card_rect, accent);

    // 4. Overhanging 3D Isometric Board PNG (straddles the top edge of the card)
    let bob = ((time * 2.0 + match art {
        BoardArt::Arduino => 0.0,
        BoardArt::Esp32 => 2.1,
        BoardArt::Stm32 => 4.2,
    })
    .sin() as f32)
        * (2.0 + hover_t * 2.5);

    let board_center = egui::pos2(card_rect.center().x, card_rect.top() + 20.0 + bob);
    let board_size = 158.0 + hover_t * 8.0;
    let board_rect = egui::Rect::from_center_size(board_center, egui::vec2(board_size, board_size));

    let board_img = match art {
        BoardArt::Arduino => egui::include_image!("../../assets/arduino_3d.png"),
        BoardArt::Esp32 => egui::include_image!("../../assets/esp32_3d.png"),
        BoardArt::Stm32 => egui::include_image!("../../assets/stm32_3d.png"),
    };
    egui::Image::new(board_img)
        .maintain_aspect_ratio(true)
        .paint_at(ui, board_rect);

    // 5. Card text + bullets + Launch button
    let content_rect = egui::Rect::from_min_max(
        egui::pos2(card_rect.left() + 22.0, card_rect.top() + 106.0),
        egui::pos2(card_rect.right() - 22.0, card_rect.bottom() - 20.0),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(content_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );

    child.vertical_centered(|ui| {
        ui.label(egui::RichText::new(title).size(24.0).strong().color(accent));
    });
    child.add_space(12.0);

    for b in bullets {
        child.horizontal(|ui| {
            let (dot_r, _) = ui.allocate_exact_size(egui::vec2(8.0, 14.0), egui::Sense::hover());
            ui.painter().circle_filled(dot_r.center(), 2.8, accent);
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(*b)
                    .size(12.5)
                    .color(egui::Color32::from_rgb(210, 224, 238)),
            );
        });
        child.add_space(6.0);
    }

    // Push Launch button to the bottom of the card
    let remaining_h = (child.available_height() - 40.0).max(8.0);
    child.add_space(remaining_h);

    let btn_clicked = child
        .vertical_centered_justified(|ui| {
            ui.add(
                egui::Button::new(
                    egui::RichText::new(button_label)
                        .size(13.5)
                        .strong()
                        .color(egui::Color32::WHITE),
                )
                .fill(egui::Color32::from_rgba_unmultiplied(
                    accent.r(),
                    accent.g(),
                    accent.b(),
                    if hover_t > 0.1 { 230 } else { 195 },
                ))
                .stroke(egui::Stroke::new(
                    1.0_f32,
                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 90),
                ))
                .rounding(egui::Rounding::same(8.0))
                .min_size(egui::vec2(0.0, 38.0)),
            )
        })
        .inner
        .clicked();

    if btn_clicked {
        triggered = true;
    }

    let rect_resp = ui.interact(card_rect, card_id, egui::Sense::click());
    ui.ctx().memory_mut(|m| {
        m.data.insert_temp(card_id, rect_resp.hovered());
        m.data.insert_temp(press_id, rect_resp.is_pointer_button_down_on());
    });
    if rect_resp.clicked() {
        triggered = true;
    }

    triggered
}

fn draw_card_traces(painter: &egui::Painter, rect: egui::Rect, accent: egui::Color32) {
    let col = egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 65);
    let cy = rect.top() + 54.0;
    let cx = rect.center().x;

    // Left radiating traces
    for (dy, len) in [(-14.0_f32, 85.0_f32), (0.0, 100.0), (14.0, 75.0)] {
        let p0 = egui::pos2(cx - 42.0, cy + dy);
        let p1 = egui::pos2((cx - 42.0 - len).max(rect.left() + 14.0), cy + dy);
        painter.line_segment([p0, p1], egui::Stroke::new(1.0_f32, col));
        painter.circle_filled(p1, 2.0_f32, col);
    }

    // Right radiating traces
    for (dy, len) in [(-14.0_f32, 85.0_f32), (0.0, 100.0), (14.0, 75.0)] {
        let p0 = egui::pos2(cx + 42.0, cy + dy);
        let p1 = egui::pos2((cx + 42.0 + len).min(rect.right() - 14.0), cy + dy);
        painter.line_segment([p0, p1], egui::Stroke::new(1.0_f32, col));
        painter.circle_filled(p1, 2.0_f32, col);
    }
}