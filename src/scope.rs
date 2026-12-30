use crate::theme;
use eframe::egui;
use std::collections::VecDeque;
use std::time::Duration;

const MAX_SAMPLES: usize = 240;
const CH_COLORS: [egui::Color32; 4] = [
    egui::Color32::from_rgb(0, 235, 255),  // CH1 Cyan
    egui::Color32::from_rgb(255, 185, 65), // CH2 Amber
    egui::Color32::from_rgb(120, 240, 130),// CH3 Green
    egui::Color32::from_rgb(230, 110, 255),// CH4 Magenta
];

pub struct Oscilloscope {
    channels: [VecDeque<f32>; 4],
    pub paused: bool,
    pub demo_mode: bool,
    line_buf: String,
}

impl Oscilloscope {
    pub fn new() -> Self {
        Self {
            channels: Default::default(),
            paused: false,
            demo_mode: true,
            line_buf: String::new(),
        }
    }

    pub fn clear(&mut self) {
        for ch in &mut self.channels {
            ch.clear();
        }
    }

    /// Feed raw serial text (e.g. "512\n" or "120, 450, 800\n").
    pub fn push_serial_chunk(&mut self, chunk: &str) {
        if self.paused {
            return;
        }
        self.line_buf.push_str(chunk);
        while let Some(nl) = self.line_buf.find('\n') {
            let line = self.line_buf[..nl].trim().to_string();
            self.line_buf.drain(..=nl);
            if line.is_empty() {
                continue;
            }
            let nums: Vec<f32> = line
                .split(|c: char| c == ',' || c == ' ' || c == '\t' || c == ';')
                .filter_map(|tok| {
                    let clean = tok.split(':').last().unwrap_or(tok).trim();
                    clean.parse::<f32>().ok()
                })
                .take(4)
                .collect();

            if !nums.is_empty() {
                self.demo_mode = false;
                for (i, val) in nums.into_iter().enumerate() {
                    let ch = &mut self.channels[i];
                    ch.push_back(val);
                    if ch.len() > MAX_SAMPLES {
                        ch.pop_front();
                    }
                }
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            ui.strong("Oscilloscope");
            ui.separator();
            ui.checkbox(&mut self.paused, "Pause");
            ui.checkbox(&mut self.demo_mode, "Demo Signal");
            if ui.small_button("Clear").clicked() {
                self.clear();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(&last) = self.channels[0].back() {
                    ui.label(
                        egui::RichText::new(format!("CH1: {last:.2}"))
                            .small()
                            .color(CH_COLORS[0]),
                    );
                } else if self.demo_mode {
                    ui.label(
                        egui::RichText::new("LIVE DEMO • 60Hz")
                            .small()
                            .color(theme::TEXT_MUTED),
                    );
                }
            });
        });

        let avail = ui.available_size();
        let size = egui::vec2(avail.x.max(200.0), avail.y.max(110.0));
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let painter = ui.painter();

        // Phosphor dark background
        painter.rect_filled(
            rect,
            egui::Rounding::same(6.0),
            egui::Color32::from_rgb(7, 12, 20),
        );
        painter.rect_stroke(
            rect,
            egui::Rounding::same(6.0),
            egui::Stroke::new(1.0_f32, theme::BORDER),
        );

        // Graticule grid
        let grid_col = egui::Color32::from_rgba_unmultiplied(24, 62, 84, 90);
        let cols = 10;
        let rows = 4;
        for c in 1..cols {
            let x = rect.left() + (c as f32 / cols as f32) * rect.width();
            painter.line_segment(
                [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                egui::Stroke::new(1.0_f32, grid_col),
            );
        }
        for r in 1..rows {
            let y = rect.top() + (r as f32 / rows as f32) * rect.height();
            let stroke_col = if r == rows / 2 {
                egui::Color32::from_rgba_unmultiplied(40, 115, 145, 130)
            } else {
                grid_col
            };
            painter.line_segment(
                [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                egui::Stroke::new(1.0_f32, stroke_col),
            );
        }

        let plot_rect = rect.shrink2(egui::vec2(8.0, 10.0));

        if self.demo_mode && self.channels.iter().all(|c| c.is_empty()) {
            if !self.paused {
                ctx.request_repaint_after(Duration::from_millis(24));
            }
            let t = ui.input(|i| i.time) as f32;
            let n = 160;

            // CH1: glowing sine wave
            let mut sine_pts = Vec::with_capacity(n);
            // CH2: digital PWM / clock square wave
            let mut sq_pts = Vec::with_capacity(n);

            for i in 0..n {
                let frac = i as f32 / (n - 1) as f32;
                let x = plot_rect.left() + frac * plot_rect.width();

                let s = ((frac * 14.0 - t * 3.2).sin() * 0.34 + 0.42).clamp(0.05, 0.95);
                sine_pts.push(egui::pos2(x, plot_rect.bottom() - s * plot_rect.height()));

                let high = ((frac * 10.0 - t * 2.4).sin()) >= 0.0;
                let q = if high { 0.24 } else { 0.08 };
                sq_pts.push(egui::pos2(x, plot_rect.bottom() - q * plot_rect.height()));
            }

            draw_glow_trace(painter, &sine_pts, CH_COLORS[0]);
            draw_glow_trace(painter, &sq_pts, CH_COLORS[1]);
            return;
        }

        // Real serial data plotting
        let mut min_v = f32::INFINITY;
        let mut max_v = f32::NEG_INFINITY;
        for ch in &self.channels {
            for &v in ch {
                min_v = min_v.min(v);
                max_v = max_v.max(v);
            }
        }
        if !min_v.is_finite() || !max_v.is_finite() {
            return;
        }
        if (max_v - min_v).abs() < 1e-3 {
            min_v -= 1.0;
            max_v += 1.0;
        }

        for (idx, ch) in self.channels.iter().enumerate() {
            if ch.len() < 2 {
                continue;
            }
            let len = ch.len();
            let pts: Vec<egui::Pos2> = ch
                .iter()
                .enumerate()
                .map(|(i, &v)| {
                    let fx = i as f32 / (len - 1) as f32;
                    let fy = (v - min_v) / (max_v - min_v);
                    egui::pos2(
                        plot_rect.left() + fx * plot_rect.width(),
                        plot_rect.bottom() - fy * plot_rect.height(),
                    )
                })
                .collect();
            draw_glow_trace(painter, &pts, CH_COLORS[idx]);
        }
    }
}

fn draw_glow_trace(painter: &egui::Painter, pts: &[egui::Pos2], color: egui::Color32) {
    if pts.len() < 2 {
        return;
    }
    let glow = egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 55);
    painter.add(egui::Shape::line(pts.to_vec(), egui::Stroke::new(5.0_f32, glow)));
    painter.add(egui::Shape::line(pts.to_vec(), egui::Stroke::new(1.8_f32, color)));
}