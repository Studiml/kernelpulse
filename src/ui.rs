use eframe::egui;
use std::collections::VecDeque;

// Palet Warna Material 3 AMOLED ala Franco Kernel Manager
pub const BG_AMOLED: egui::Color32 = egui::Color32::from_rgb(0, 0, 0);
pub const SURFACE_CARD: egui::Color32 = egui::Color32::from_rgb(17, 20, 26);
pub const SURFACE_ELEVATED: egui::Color32 = egui::Color32::from_rgb(24, 29, 38);
pub const BORDER_SUBTLE: egui::Color32 = egui::Color32::from_rgb(38, 46, 60);
pub const TEXT_PRIMARY: egui::Color32 = egui::Color32::from_rgb(240, 244, 250);
pub const TEXT_MUTED: egui::Color32 = egui::Color32::from_rgb(142, 154, 174);

pub const ACCENT_CYAN: egui::Color32 = egui::Color32::from_rgb(56, 189, 248);
pub const ACCENT_EMERALD: egui::Color32 = egui::Color32::from_rgb(34, 197, 94);
pub const ACCENT_CORAL: egui::Color32 = egui::Color32::from_rgb(251, 113, 72);
pub const ACCENT_PURPLE: egui::Color32 = egui::Color32::from_rgb(167, 139, 250);
pub const ACCENT_AMBER: egui::Color32 = egui::Color32::from_rgb(251, 191, 36);
pub const ACCENT_RED: egui::Color32 = egui::Color32::from_rgb(239, 68, 68);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NavIcon {
    Dashboard,
    Cpu,
    Battery,
    Memory,
    Tune,
    Tools,
}

pub fn apply_fkm_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_AMOLED;
    visuals.window_fill = SURFACE_CARD;
    visuals.extreme_bg_color = egui::Color32::from_rgb(10, 12, 16);
    visuals.faint_bg_color = SURFACE_ELEVATED;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.selection.bg_fill = egui::Color32::from_rgba_unmultiplied(56, 189, 248, 60);
    visuals.selection.stroke = egui::Stroke::new(1.5_f32, ACCENT_CYAN);

    visuals.widgets.inactive.bg_fill = SURFACE_ELEVATED;
    visuals.widgets.inactive.weak_bg_fill = SURFACE_ELEVATED;
    visuals.widgets.inactive.rounding = egui::Rounding::same(12.0_f32);
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, BORDER_SUBTLE);

    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(32, 39, 52);
    visuals.widgets.hovered.rounding = egui::Rounding::same(12.0_f32);
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.2_f32, ACCENT_CYAN);

    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(40, 50, 68);
    visuals.widgets.active.rounding = egui::Rounding::same(12.0_f32);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.interact_size = egui::vec2(44.0_f32, 40.0_f32);
    style.spacing.item_spacing = egui::vec2(8.0_f32, 8.0_f32);
    style.spacing.button_padding = egui::vec2(12.0_f32, 8.0_f32);
    style.spacing.slider_width = 180.0_f32;

    style.text_styles.insert(egui::TextStyle::Heading, egui::FontId::proportional(20.0_f32));
    style.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.0_f32));
    style.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(13.5_f32));
    style.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(11.5_f32));
    style.text_styles.insert(egui::TextStyle::Monospace, egui::FontId::monospace(12.5_f32));
    ctx.set_style(style);
}

/// Kartu Material 3 dengan border tipis & sudut membulat 16px
pub fn m3_card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::none()
        .fill(SURFACE_CARD)
        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
        .rounding(egui::Rounding::same(16.0_f32))
        .inner_margin(egui::Margin::symmetric(14.0_f32, 12.0_f32))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
    ui.add_space(10.0_f32);
}

/// Header bagian di dalam kartu dengan indikator garis vertikal warna aksen
pub fn section_title(ui: &mut egui::Ui, title: &str, subtitle: Option<&str>, accent: egui::Color32) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(4.0_f32, 18.0_f32), egui::Sense::hover());
        ui.painter().rect_filled(rect, egui::Rounding::same(2.0_f32), accent);
        ui.label(egui::RichText::new(title).size(15.5_f32).strong().color(TEXT_PRIMARY));
        if let Some(sub) = subtitle {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(egui::RichText::new(sub).size(12.0_f32).color(accent));
            });
        }
    });
    ui.add_space(6.0_f32);
}

/// Badge kapsul status (contoh: ROOT OK, Magisk, Slot _A)
pub fn status_pill(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    let bg = egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 36);
    egui::Frame::none()
        .fill(bg)
        .stroke(egui::Stroke::new(1.0_f32, color))
        .rounding(egui::Rounding::same(20.0_f32))
        .inner_margin(egui::Margin::symmetric(10.0_f32, 3.0_f32))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).size(11.0_f32).strong().color(color));
        });
}

/// Chip kapsul interaktif untuk memilih Governor / Frekuensi / Scheduler
pub fn pill_chip(ui: &mut egui::Ui, text: &str, selected: bool, accent: egui::Color32) -> bool {
    let bg = if selected {
        egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 52)
    } else {
        SURFACE_ELEVATED
    };
    let stroke_col = if selected { accent } else { BORDER_SUBTLE };
    let text_col = if selected { TEXT_PRIMARY } else { TEXT_MUTED };

    let btn = egui::Button::new(egui::RichText::new(text).size(12.5_f32).color(text_col))
        .fill(bg)
        .stroke(egui::Stroke::new(if selected { 1.4_f32 } else { 1.0_f32 }, stroke_col))
        .rounding(egui::Rounding::same(20.0_f32));

    ui.add(btn).clicked()
}

/// Tombol aksen penuh ala Material 3
pub fn action_button(ui: &mut egui::Ui, text: &str, color: egui::Color32) -> bool {
    let bg = egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 44);
    let btn = egui::Button::new(egui::RichText::new(text).size(13.5_f32).strong().color(color))
        .fill(bg)
        .stroke(egui::Stroke::new(1.2_f32, color))
        .rounding(egui::Rounding::same(12.0_f32))
        .min_size(egui::vec2(ui.available_width(), 40.0_f32));
    ui.add(btn).clicked()
}

/// Toggle Switch Material 3 mulus (bukan checkbox kotak desktop!)
pub fn material_switch(ui: &mut egui::Ui, on: &mut bool) -> bool {
    let desired_size = egui::vec2(48.0_f32, 26.0_f32);
    let (rect, mut response) = ui.allocate_exact_size(desired_size, egui::Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }

    let how_on = ui.ctx().animate_bool(response.id, *on);
    let track_color = if *on {
        egui::Color32::from_rgba_unmultiplied(56, 189, 248, 210)
    } else {
        egui::Color32::from_rgb(45, 53, 68)
    };

    let painter = ui.painter();
    let radius = rect.height() * 0.5_f32;
    painter.rect_filled(rect, egui::Rounding::same(radius), track_color);

    let thumb_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
    let thumb_center = egui::pos2(thumb_x, rect.center().y);
    let thumb_r = radius - 3.5_f32;
    painter.circle_filled(
        thumb_center,
        thumb_r,
        if *on { BG_AMOLED } else { TEXT_PRIMARY },
    );

    response.changed()
}

/// Pengukur Melingkar (Arc Gauge 270°) ala Dashboard Franco Kernel Manager
pub fn arc_gauge_card(
    ui: &mut egui::Ui,
    title: &str,
    value_text: &str,
    sub_text: &str,
    fraction: f32,
    color: egui::Color32,
) {
    egui::Frame::none()
        .fill(SURFACE_CARD)
        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
        .rounding(egui::Rounding::same(16.0_f32))
        .inner_margin(egui::Margin::symmetric(10.0_f32, 10.0_f32))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new(title).size(12.0_f32).color(TEXT_MUTED));
                let size = 84.0_f32;
                let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
                let painter = ui.painter_at(rect);
                let center = rect.center();
                let radius = size * 0.41_f32;
                let start_angle = 135.0_f32.to_radians();
                let sweep_total = 270.0_f32.to_radians();

                // Track belakang
                draw_arc(
                    &painter,
                    center,
                    radius,
                    start_angle,
                    sweep_total,
                    egui::Stroke::new(7.0_f32, egui::Color32::from_rgb(32, 38, 50)),
                );

                // Arc nilai aktif
                let clamped = fraction.clamp(0.0_f32, 1.0_f32);
                if clamped > 0.01_f32 {
                    draw_arc(
                        &painter,
                        center,
                        radius,
                        start_angle,
                        sweep_total * clamped,
                        egui::Stroke::new(7.0_f32, color),
                    );
                }

                // Teks nilai di tengah lingkaran
                painter.text(
                    center,
                    egui::Align2::CENTER_CENTER,
                    value_text,
                    egui::FontId::proportional(17.0_f32),
                    TEXT_PRIMARY,
                );
                ui.label(egui::RichText::new(sub_text).size(11.5_f32).color(color));
            });
        });
}

fn draw_arc(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    start_rad: f32,
    sweep_rad: f32,
    stroke: egui::Stroke,
) {
    let steps = 28usize;
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let angle = start_rad + sweep_rad * t;
        pts.push(egui::pos2(
            center.x + radius * angle.cos(),
            center.y + radius * angle.sin(),
        ));
    }
    painter.add(egui::Shape::line(pts, stroke));
}

/// Grafik Sparkline Live dengan area gradasi transparan di bawah kurva
pub fn sparkline_card(
    ui: &mut egui::Ui,
    title: &str,
    current_badge: &str,
    data: &VecDeque<f32>,
    min_y: f32,
    max_y: f32,
    color: egui::Color32,
) {
    m3_card(ui, |ui| {
        section_title(ui, title, Some(current_badge), color);
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 78.0_f32), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, egui::Rounding::same(10.0_f32), egui::Color32::from_rgb(10, 13, 18));

        // 3 garis grid halus
        for i in 1..3 {
            let y = rect.top() + rect.height() * (i as f32 / 3.0_f32);
            painter.line_segment(
                [egui::pos2(rect.left() + 4.0_f32, y), egui::pos2(rect.right() - 4.0_f32, y)],
                egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 16)),
            );
        }

        if data.len() < 2 {
            return;
        }
        let span = (max_y - min_y).max(1.0_f32);
        let step_x = rect.width() / (data.len() - 1) as f32;
        let points: Vec<egui::Pos2> = data
            .iter()
            .enumerate()
            .map(|(i, &val)| {
                let x = rect.left() + i as f32 * step_x;
                let norm = ((val - min_y) / span).clamp(0.0_f32, 1.0_f32);
                let y = rect.bottom() - 4.0_f32 - norm * (rect.height() - 8.0_f32);
                egui::pos2(x, y)
            })
            .collect();

        // Isi area bawah garis memakai trapesium cembung per segmen
        let fill = egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 38);
        for w in points.windows(2) {
            let quad = vec![
                w[0],
                w[1],
                egui::pos2(w[1].x, rect.bottom()),
                egui::pos2(w[0].x, rect.bottom()),
            ];
            painter.add(egui::Shape::convex_polygon(quad, fill, egui::Stroke::NONE));
        }

        painter.add(egui::Shape::line(points, egui::Stroke::new(2.4_f32, color)));
    });
}

/// Tombol Navigasi Bawah bergaya Material 3 lengkap dengan ikon vektor kustom
pub fn bottom_nav_item(
    ui: &mut egui::Ui,
    icon: NavIcon,
    label: &str,
    selected: bool,
    width: f32,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 52.0_f32), egui::Sense::click());
    let painter = ui.painter();

    let icon_center = egui::pos2(rect.center().x, rect.top() + 18.0_f32);
    if selected {
        let pill = egui::Rect::from_center_size(icon_center, egui::vec2(46.0_f32, 26.0_f32));
        painter.rect_filled(
            pill,
            egui::Rounding::same(13.0_f32),
            egui::Color32::from_rgba_unmultiplied(56, 189, 248, 45),
        );
    }

    let col = if selected { ACCENT_CYAN } else { TEXT_MUTED };
    draw_vector_icon(painter, icon, icon_center, col);

    painter.text(
        egui::pos2(rect.center().x, rect.bottom() - 10.0_f32),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(10.5_f32),
        col,
    );

    response.clicked()
}

fn draw_vector_icon(painter: &egui::Painter, icon: NavIcon, c: egui::Pos2, color: egui::Color32) {
    let st = egui::Stroke::new(1.7_f32, color);
    match icon {
        NavIcon::Dashboard => {
            // Ikon speedometer
            draw_arc(painter, c + egui::vec2(0.0_f32, 2.0_f32), 7.5_f32, 160.0_f32.to_radians(), 220.0_f32.to_radians(), st);
            painter.line_segment([c + egui::vec2(0.0_f32, 2.0_f32), c + egui::vec2(4.5_f32, -3.0_f32)], st);
            painter.circle_filled(c + egui::vec2(0.0_f32, 2.0_f32), 1.8_f32, color);
        }
        NavIcon::Cpu => {
            // Ikon microchip CPU
            let r = egui::Rect::from_center_size(c, egui::vec2(10.0_f32, 10.0_f32));
            painter.rect_stroke(r, egui::Rounding::same(2.0_f32), st);
            for d in [-2.5_f32, 2.5_f32] {
                painter.line_segment([egui::pos2(c.x + d, r.top() - 3.0_f32), egui::pos2(c.x + d, r.top())], st);
                painter.line_segment([egui::pos2(c.x + d, r.bottom()), egui::pos2(c.x + d, r.bottom() + 3.0_f32)], st);
                painter.line_segment([egui::pos2(r.left() - 3.0_f32, c.y + d), egui::pos2(r.left(), c.y + d)], st);
                painter.line_segment([egui::pos2(r.right(), c.y + d), egui::pos2(r.right() + 3.0_f32, c.y + d)], st);
            }
        }
        NavIcon::Battery => {
            // Ikon baterai + terminal atas
            let body = egui::Rect::from_center_size(c + egui::vec2(0.0_f32, 1.0_f32), egui::vec2(10.0_f32, 14.0_f32));
            painter.rect_stroke(body, egui::Rounding::same(2.0_f32), st);
            let cap = egui::Rect::from_center_size(egui::pos2(c.x, body.top() - 1.5_f32), egui::vec2(4.5_f32, 2.5_f32));
            painter.rect_filled(cap, egui::Rounding::same(1.0_f32), color);
            let fill = egui::Rect::from_min_max(
                egui::pos2(body.left() + 2.5_f32, body.center().y),
                egui::pos2(body.right() - 2.5_f32, body.bottom() - 2.5_f32),
            );
            painter.rect_filled(fill, egui::Rounding::same(1.0_f32), color);
        }
        NavIcon::Memory => {
            // Ikon tumpukan memori / I/O
            for dy in [-5.0_f32, 0.0_f32, 5.0_f32] {
                painter.line_segment(
                    [egui::pos2(c.x - 7.0_f32, c.y + dy), egui::pos2(c.x + 7.0_f32, c.y + dy)],
                    st,
                );
            }
        }
        NavIcon::Tune => {
            // Ikon 3 slider horizontal
            for (dy, kx) in [(-5.0_f32, -2.5_f32), (0.0_f32, 3.0_f32), (5.0_f32, -1.0_f32)] {
                painter.line_segment(
                    [egui::pos2(c.x - 7.5_f32, c.y + dy), egui::pos2(c.x + 7.5_f32, c.y + dy)],
                    st,
                );
                painter.circle_filled(egui::pos2(c.x + kx, c.y + dy), 2.3_f32, color);
            }
        }
        NavIcon::Tools => {
            // Ikon terminal >_
            painter.line_segment([egui::pos2(c.x - 6.0_f32, c.y - 4.0_f32), egui::pos2(c.x - 1.5_f32, c.y)], st);
            painter.line_segment([egui::pos2(c.x - 6.0_f32, c.y + 4.0_f32), egui::pos2(c.x - 1.5_f32, c.y)], st);
            painter.line_segment([egui::pos2(c.x + 0.5_f32, c.y + 4.0_f32), egui::pos2(c.x + 6.5_f32, c.y + 4.0_f32)], st);
        }
    }
}
