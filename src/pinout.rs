use crate::theme;
use eframe::egui;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BoardKind {
    ArduinoUno,
    ArduinoNano,
    Esp32Dev,
    Esp01S,
    Stm32BluePill,
}

impl BoardKind {
    pub fn from_arduino_label(label: &str) -> Self {
        let low = label.to_ascii_lowercase();
        if low.contains("esp-01") {
            BoardKind::Esp01S
        } else if low.contains("esp32")
            || low.contains("esp8266")
            || low.contains("nodemcu")
            || low.contains("wemos")
        {
            BoardKind::Esp32Dev
        } else if low.contains("nano") {
            BoardKind::ArduinoNano
        } else {
            BoardKind::ArduinoUno
        }
    }

    pub fn from_esp_target(_target: &str) -> Self {
        BoardKind::Esp32Dev
    }

    pub fn title(self) -> &'static str {
        match self {
            BoardKind::ArduinoUno => "Arduino Uno R3 / Mark 4",
            BoardKind::ArduinoNano => "Arduino Nano (ATmega328P)",
            BoardKind::Esp32Dev => "ESP32 / S3 / C3 DevKit",
            BoardKind::Esp01S => "ESP-01S (ESP8266 8-Pin)",
            BoardKind::Stm32BluePill => "STM32F103 / Cube Target",
        }
    }

    pub fn led_pin_label(self) -> &'static str {
        match self {
            BoardKind::ArduinoUno | BoardKind::ArduinoNano => "D13 (LED_BUILTIN)",
            BoardKind::Esp32Dev => "GPIO2 (Onboard LED)",
            BoardKind::Esp01S => "GPIO2 (Blue LED)",
            BoardKind::Stm32BluePill => "PC13 (User LED)",
        }
    }

    fn voltage_badge(self) -> &'static str {
        match self {
            BoardKind::ArduinoUno | BoardKind::ArduinoNano => "5V Logic",
            BoardKind::Esp32Dev | BoardKind::Esp01S | BoardKind::Stm32BluePill => "3.3V Logic",
        }
    }
}

struct CalloutPin {
    name: &'static str,
    role: &'static str,
    /// Normalized (x, y) anchor on the 3D board image (0.0..1.0)
    pin_pos: (f32, f32),
    /// Normalized (x, y) position of the pill badge inside the canvas (0.0..1.0)
    badge_pos: (f32, f32),
    color: egui::Color32,
    is_led: bool,
}

const C_PWR_5V: egui::Color32 = egui::Color32::from_rgb(240, 95, 80);
const C_PWR_3V: egui::Color32 = egui::Color32::from_rgb(245, 185, 65);
const C_GND: egui::Color32 = egui::Color32::from_rgb(130, 155, 180);
const C_LED: egui::Color32 = egui::Color32::from_rgb(70, 235, 130);
const C_BUS: egui::Color32 = egui::Color32::from_rgb(0, 225, 255);

fn board_callouts(board: BoardKind) -> &'static [CalloutPin] {
    match board {
        BoardKind::ArduinoUno | BoardKind::ArduinoNano => &[
            CalloutPin {
                name: "GND",
                role: "Ground Rail",
                pin_pos: (0.43, 0.30),
                badge_pos: (0.36, 0.11),
                color: C_GND,
                is_led: false,
            },
            CalloutPin {
                name: "5V",
                role: "5V Regulated Power",
                pin_pos: (0.35, 0.37),
                badge_pos: (0.20, 0.21),
                color: C_PWR_5V,
                is_led: false,
            },
            CalloutPin {
                name: "3.3V",
                role: "3.3V Regulated Out (50mA)",
                pin_pos: (0.29, 0.43),
                badge_pos: (0.14, 0.34),
                color: C_PWR_3V,
                is_led: false,
            },
            CalloutPin {
                name: "D13",
                role: "LED_BUILTIN / SPI SCK",
                pin_pos: (0.64, 0.36),
                badge_pos: (0.82, 0.16),
                color: C_LED,
                is_led: true,
            },
            CalloutPin {
                name: "TX/RX",
                role: "UART0 Serial (D1 / D0)",
                pin_pos: (0.71, 0.41),
                badge_pos: (0.86, 0.29),
                color: C_BUS,
                is_led: false,
            },
            CalloutPin {
                name: "GND",
                role: "Power Header Ground",
                pin_pos: (0.67, 0.68),
                badge_pos: (0.85, 0.72),
                color: C_GND,
                is_led: false,
            },
            CalloutPin {
                name: "A0-A5",
                role: "10-bit Analog / I2C (A4/A5)",
                pin_pos: (0.58, 0.74),
                badge_pos: (0.78, 0.86),
                color: C_PWR_3V,
                is_led: false,
            },
            CalloutPin {
                name: "VIN",
                role: "7-12V Barrel / VIN Input",
                pin_pos: (0.37, 0.73),
                badge_pos: (0.17, 0.84),
                color: C_PWR_5V,
                is_led: false,
            },
        ],
        BoardKind::Esp32Dev | BoardKind::Esp01S => &[
            CalloutPin {
                name: "3V3",
                role: "3.3V Rail (Max 3.3V Logic!)",
                pin_pos: (0.44, 0.73),
                badge_pos: (0.16, 0.82),
                color: C_PWR_3V,
                is_led: false,
            },
            CalloutPin {
                name: "5V",
                role: "USB 5V VBUS",
                pin_pos: (0.49, 0.69),
                badge_pos: (0.28, 0.90),
                color: C_PWR_5V,
                is_led: false,
            },
            CalloutPin {
                name: "EN",
                role: "Chip Enable / Reset Button",
                pin_pos: (0.20, 0.56),
                badge_pos: (0.13, 0.38),
                color: C_GND,
                is_led: false,
            },
            CalloutPin {
                name: "IO2",
                role: "Onboard Blue LED / Boot",
                pin_pos: (0.55, 0.62),
                badge_pos: (0.84, 0.76),
                color: C_LED,
                is_led: true,
            },
            CalloutPin {
                name: "TX/RX",
                role: "UART0 Flash & Monitor",
                pin_pos: (0.58, 0.31),
                badge_pos: (0.34, 0.12),
                color: C_BUS,
                is_led: false,
            },
            CalloutPin {
                name: "GND",
                role: "Ground",
                pin_pos: (0.64, 0.26),
                badge_pos: (0.82, 0.16),
                color: C_GND,
                is_led: false,
            },
        ],
        BoardKind::Stm32BluePill => &[
            CalloutPin {
                name: "PC13",
                role: "Onboard User LED (Active Low)",
                pin_pos: (0.63, 0.26),
                badge_pos: (0.82, 0.14),
                color: C_LED,
                is_led: true,
            },
            CalloutPin {
                name: "SWD",
                role: "ST-LINK SWDIO / SWCLK",
                pin_pos: (0.76, 0.30),
                badge_pos: (0.85, 0.30),
                color: C_BUS,
                is_led: false,
            },
            CalloutPin {
                name: "3.3V",
                role: "3.3V Regulated Rail",
                pin_pos: (0.82, 0.42),
                badge_pos: (0.85, 0.72),
                color: C_PWR_3V,
                is_led: false,
            },
            CalloutPin {
                name: "PA9/10",
                role: "USART1 TX / RX Bootloader",
                pin_pos: (0.42, 0.39),
                badge_pos: (0.20, 0.18),
                color: C_BUS,
                is_led: false,
            },
            CalloutPin {
                name: "5V",
                role: "USB 5V Input",
                pin_pos: (0.22, 0.64),
                badge_pos: (0.16, 0.82),
                color: C_PWR_5V,
                is_led: false,
            },
            CalloutPin {
                name: "GND",
                role: "Ground",
                pin_pos: (0.36, 0.72),
                badge_pos: (0.42, 0.90),
                color: C_GND,
                is_led: false,
            },
        ],
    }
}

/// Extracts `(on_ms, off_ms)` from Arduino `delay(N)`, ESP-IDF `pdMS_TO_TICKS(N)`, or STM32 `HAL_Delay(N)`.
pub fn parse_blink_timing(code: &str) -> Option<(u64, u64)> {
    let mut delays = Vec::new();
    for needle in ["delay(", "pdMS_TO_TICKS(", "HAL_Delay("] {
        let mut rest = code;
        while let Some(pos) = rest.find(needle) {
            let after = &rest[pos + needle.len()..];
            if let Some(end) = after.find(')') {
                let num_str = after[..end].trim();
                if let Ok(ms) = num_str.parse::<u64>() {
                    if (10..=10_000).contains(&ms) {
                        delays.push(ms);
                    }
                }
            }
            rest = after;
        }
    }
    match delays.as_slice() {
        [] => None,
        [single] => Some((*single, *single)),
        [first, second, ..] => Some((*first, *second)),
    }
}

pub struct PinoutPanel {
    pub visible: bool,
    pub simulate_led: bool,
}

impl PinoutPanel {
    pub fn new(default_visible: bool) -> Self {
        Self {
            visible: default_visible,
            simulate_led: true,
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        board: BoardKind,
        code: Option<&str>,
    ) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Interactive 3D Hardware Pinout")
                    .strong()
                    .size(13.0)
                    .color(theme::TEXT_PRIMARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(board.voltage_badge())
                        .small()
                        .strong()
                        .color(theme::AMBER_WARN),
                );
            });
        });

        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(board.title()).small().color(theme::CYAN));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let timing = code.and_then(parse_blink_timing);
                let (on_ms, off_ms) = timing.unwrap_or((500, 500));
                if self.simulate_led {
                    let lbl = if timing.is_some() {
                        format!("{on_ms}ms / {off_ms}ms")
                    } else {
                        String::from("500ms")
                    };
                    ui.label(egui::RichText::new(lbl).small().color(theme::GREEN_OK));
                }
                ui.checkbox(&mut self.simulate_led, "LED Sim");
            });
        });

        ui.separator();

        let (on_ms, off_ms) = code.and_then(parse_blink_timing).unwrap_or((500, 500));
        let led_on = if self.simulate_led {
            ctx.request_repaint_after(Duration::from_millis(33));
            let period = (on_ms + off_ms).max(20) as f64 / 1000.0;
            let on_sec = on_ms as f64 / 1000.0;
            let phase = ui.input(|i| i.time) % period;
            phase < on_sec
        } else {
            false
        };

        // Main 3D board stage
        let avail = ui.available_size();
        let canvas_w = avail.x.max(260.0);
        let canvas_h = (avail.y - 38.0).clamp(260.0, 420.0);
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(canvas_w, canvas_h), egui::Sense::hover());

        // Dark stage backdrop + subtle center spotlight
        let painter = ui.painter();
        painter.rect_filled(
            rect,
            egui::Rounding::same(10.0),
            egui::Color32::from_rgb(9, 14, 23),
        );
        painter.rect_stroke(
            rect,
            egui::Rounding::same(10.0),
            egui::Stroke::new(1.0_f32, theme::BORDER),
        );
        painter.circle_filled(
            rect.center(),
            rect.width().min(rect.height()) * 0.36,
            egui::Color32::from_rgba_unmultiplied(0, 180, 225, 16),
        );

        // 3D Isometric Board PNG
        let board_img = match board {
            BoardKind::ArduinoUno | BoardKind::ArduinoNano => {
                egui::include_image!("../assets/arduino_3d.png")
            }
            BoardKind::Esp32Dev | BoardKind::Esp01S => {
                egui::include_image!("../assets/esp32_3d.png")
            }
            BoardKind::Stm32BluePill => egui::include_image!("../assets/stm32_3d.png"),
        };

        let img_side = (rect.width().min(rect.height()) * 0.78).max(160.0);
        let img_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(img_side, img_side));
        egui::Image::new(board_img)
            .maintain_aspect_ratio(true)
            .paint_at(ui, img_rect);

        // Angled callout lines + glowing pill badges
        let callouts = board_callouts(board);
        for (i, pin) in callouts.iter().enumerate() {
            let p_board = egui::pos2(
                img_rect.left() + pin.pin_pos.0 * img_rect.width(),
                img_rect.top() + pin.pin_pos.1 * img_rect.height(),
            );
            let p_badge = egui::pos2(
                rect.left() + pin.badge_pos.0 * rect.width(),
                rect.top() + pin.badge_pos.1 * rect.height(),
            );

            // Pill badge rect
            let badge_w = (pin.name.len() as f32 * 7.5 + 16.0).max(44.0);
            let badge_rect = egui::Rect::from_center_size(p_badge, egui::vec2(badge_w, 20.0));

            let resp = ui
                .interact(
                    badge_rect.expand(4.0),
                    ui.id().with(("pin_callout", i, pin.name)),
                    egui::Sense::hover(),
                )
                .on_hover_text(format!("{} — {}", pin.name, pin.role));

            let hovered = resp.hovered();
            let p = ui.painter();

            // Elbow point for clean angled PCB-style leader line
            let elbow = egui::pos2(p_board.x + (p_badge.x - p_board.x) * 0.45, p_badge.y);
            let line_col = egui::Color32::from_rgba_unmultiplied(
                pin.color.r(),
                pin.color.g(),
                pin.color.b(),
                if hovered { 255 } else { 185 },
            );

            p.add(egui::Shape::line(
                vec![p_board, elbow, p_badge],
                egui::Stroke::new(if hovered { 1.8_f32 } else { 1.2_f32 }, line_col),
            ));

            // Glowing anchor dot on the 3D board
            if pin.is_led && led_on {
                p.circle_filled(
                    p_board,
                    11.0_f32,
                    egui::Color32::from_rgba_unmultiplied(pin.color.r(), pin.color.g(), pin.color.b(), 65),
                );
                p.circle_filled(p_board, 4.5_f32, egui::Color32::WHITE);
            } else {
                p.circle_filled(p_board, if hovered { 4.2 } else { 3.0 }, pin.color);
            }

            // Pill badge background + border + text
            p.rect_filled(
                badge_rect,
                egui::Rounding::same(5.0),
                if hovered {
                    egui::Color32::from_rgba_unmultiplied(24, 38, 56, 245)
                } else {
                    egui::Color32::from_rgba_unmultiplied(12, 20, 32, 230)
                },
            );
            p.rect_stroke(
                badge_rect,
                egui::Rounding::same(5.0),
                egui::Stroke::new(if hovered { 1.6_f32 } else { 1.1_f32 }, line_col),
            );
            p.text(
                badge_rect.center(),
                egui::Align2::CENTER_CENTER,
                pin.name,
                egui::FontId::monospace(10.5),
                if hovered {
                    egui::Color32::WHITE
                } else {
                    pin.color
                },
            );
        }

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            theme::status_dot(
                ui,
                if led_on { C_LED } else { theme::TEXT_MUTED },
                board.led_pin_label(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new("Hover badges for specs")
                        .small()
                        .color(theme::TEXT_MUTED),
                );
            });
        });
    }
}