use egui::{
    Align2, Color32, FontId, Frame, Margin, Pos2, Rect, Response, Rounding, Sense, Shape, Stroke,
    Ui, Vec2, Visuals,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccentTheme {
    Cyan,
    Emerald,
    Crimson,
}

impl AccentTheme {
    pub fn next(self) -> Self {
        match self {
            Self::Cyan => Self::Emerald,
            Self::Emerald => Self::Crimson,
            Self::Crimson => Self::Cyan,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Cyan => "FKM Cyan",
            Self::Emerald => "Emerald",
            Self::Crimson => "Crimson",
        }
    }

    pub fn color(self) -> Color32 {
        match self {
            Self::Cyan => Color32::from_rgb(0, 210, 255),
            Self::Emerald => Color32::from_rgb(16, 185, 129),
            Self::Crimson => Color32::from_rgb(255, 82, 82),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg: Color32,
    pub surface: Color32,
    pub surface_hi: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub accent: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub danger: Color32,
}

impl Palette {
    pub fn new(theme: AccentTheme) -> Self {
        Self {
            bg: Color32::from_rgb(0, 0, 0),
            surface: Color32::from_rgb(15, 18, 24),
            surface_hi: Color32::from_rgb(24, 29, 38),
            border: Color32::from_rgb(35, 42, 54),
            text: Color32::from_rgb(241, 245, 249),
            text_dim: Color32::from_rgb(138, 150, 168),
            accent: theme.color(),
            ok: Color32::from_rgb(34, 197, 94),
            warn: Color32::from_rgb(245, 158, 11),
            danger: Color32::from_rgb(239, 68, 68),
        }
    }
}

pub fn apply_theme(ctx: &egui::Context, pal: &Palette) {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = pal.bg;
    visuals.window_fill = pal.surface;
    visuals.extreme_bg_color = Color32::from_rgb(8, 10, 14);
    visuals.faint_bg_color = pal.surface_hi;
    visuals.selection.bg_fill = pal.accent.gamma_multiply(0.28);
    visuals.selection.stroke = Stroke::new(1.0_f32, pal.accent);
    visuals.override_text_color = Some(pal.text);

    visuals.widgets.noninteractive.bg_fill = pal.surface;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal.border);
    visuals.widgets.noninteractive.rounding = Rounding::same(12.0);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.text);

    visuals.widgets.inactive.bg_fill = pal.surface_hi;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.border);
    visuals.widgets.inactive.rounding = Rounding::same(10.0);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.text);

    visuals.widgets.hovered.bg_fill = pal.accent.gamma_multiply(0.20);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, pal.accent);
    visuals.widgets.hovered.rounding = Rounding::same(10.0);

    visuals.widgets.active.bg_fill = pal.accent.gamma_multiply(0.35);
    visuals.widgets.active.bg_stroke = Stroke::new(1.2_f32, pal.accent);
    visuals.widgets.active.rounding = Rounding::same(10.0);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 8.0);
    style.spacing.interact_size.y = 34.0;
    style.spacing.slider_width = 160.0;
    ctx.set_style(style);
}

#[derive(Clone, Copy, Debug)]
pub enum IconKind {
    Dashboard,
    Cpu,
    Gpu,
    Memory,
    Tools,
    Battery,
    Refresh,
    Folder,
    File,
    Back,
    Bolt,
    Thermometer,
    Shield,
    Palette,
    Bell,
}

pub fn draw_icon(painter: &egui::Painter, center: Pos2, size: f32, kind: IconKind, color: Color32) {
    let r = size * 0.45;
    let stroke = Stroke::new((size * 0.095).max(1.4), color);

    match kind {
        IconKind::Dashboard => {
            let gap = size * 0.08;
            let b = (size * 0.36).max(3.0);
            let ox = center.x - b - gap * 0.5;
            let oy = center.y - b - gap * 0.5;
            let rects = [
                Rect::from_min_size(Pos2::new(ox, oy), Vec2::splat(b)),
                Rect::from_min_size(Pos2::new(ox + b + gap, oy), Vec2::splat(b)),
                Rect::from_min_size(Pos2::new(ox, oy + b + gap), Vec2::splat(b)),
                Rect::from_min_size(Pos2::new(ox + b + gap, oy + b + gap), Vec2::splat(b)),
            ];
            for rc in rects {
                painter.rect_stroke(rc, Rounding::same(2.0), stroke);
            }
        }
        IconKind::Cpu => {
            let core = Rect::from_center_size(center, Vec2::splat(r * 1.25));
            painter.rect_stroke(core, Rounding::same(2.5), stroke);
            let inner = Rect::from_center_size(center, Vec2::splat(r * 0.5));
            painter.rect_filled(inner, Rounding::same(1.0), color);
            let pin = r * 0.32;
            for offset in [-r * 0.32, r * 0.32] {
                // Top & bottom pins
                painter.line_segment(
                    [Pos2::new(center.x + offset, core.min.y), Pos2::new(center.x + offset, core.min.y - pin)],
                    stroke,
                );
                painter.line_segment(
                    [Pos2::new(center.x + offset, core.max.y), Pos2::new(center.x + offset, core.max.y + pin)],
                    stroke,
                );
                // Left & right pins
                painter.line_segment(
                    [Pos2::new(core.min.x, center.y + offset), Pos2::new(core.min.x - pin, center.y + offset)],
                    stroke,
                );
                painter.line_segment(
                    [Pos2::new(core.max.x, center.y + offset), Pos2::new(core.max.x + pin, center.y + offset)],
                    stroke,
                );
            }
        }
        IconKind::Gpu | IconKind::Bolt => {
            let pts = vec![
                Pos2::new(center.x + r * 0.15, center.y - r),
                Pos2::new(center.x - r * 0.55, center.y + r * 0.08),
                Pos2::new(center.x + r * 0.05, center.y + r * 0.08),
                Pos2::new(center.x - r * 0.15, center.y + r),
                Pos2::new(center.x + r * 0.55, center.y - r * 0.08),
                Pos2::new(center.x - r * 0.05, center.y - r * 0.08),
                Pos2::new(center.x + r * 0.15, center.y - r),
            ];
            painter.add(Shape::line(pts, stroke));
        }
        IconKind::Memory => {
            let body = Rect::from_center_size(center, Vec2::new(r * 1.9, r * 1.1));
            painter.rect_stroke(body, Rounding::same(2.0), stroke);
            for i in -1..=1 {
                let x = center.x + (i as f32) * r * 0.52;
                let chip = Rect::from_center_size(Pos2::new(x, center.y), Vec2::new(r * 0.28, r * 0.55));
                painter.rect_filled(chip, Rounding::same(1.0), color);
            }
        }
        IconKind::Tools => {
            // Sliders icon (3 horizontal bars with knobs)
            for (idx, knob_x) in [-0.35_f32, 0.35_f32, -0.1_f32].iter().enumerate() {
                let y = center.y + (idx as f32 - 1.0) * r * 0.65;
                painter.line_segment(
                    [Pos2::new(center.x - r * 0.9, y), Pos2::new(center.x + r * 0.9, y)],
                    stroke,
                );
                painter.circle_filled(Pos2::new(center.x + knob_x * r, y), r * 0.22, color);
            }
        }
        IconKind::Battery => {
            let body = Rect::from_center_size(
                Pos2::new(center.x - r * 0.08, center.y),
                Vec2::new(r * 1.65, r * 1.05),
            );
            painter.rect_stroke(body, Rounding::same(2.5), stroke);
            let cap = Rect::from_min_size(
                Pos2::new(body.max.x + 1.0, center.y - r * 0.25),
                Vec2::new(r * 0.22, r * 0.5),
            );
            painter.rect_filled(cap, Rounding::same(1.0), color);
            let fill = body.shrink(3.0);
            painter.rect_filled(fill, Rounding::same(1.0), color.gamma_multiply(0.55));
        }
        IconKind::Refresh => {
            let mut pts = Vec::with_capacity(14);
            for i in 0..=12 {
                let ang = -0.3 + (i as f32 / 12.0) * 5.0;
                pts.push(Pos2::new(center.x + ang.cos() * r * 0.78, center.y + ang.sin() * r * 0.78));
            }
            painter.add(Shape::line(pts, stroke));
            let tip = Pos2::new(center.x + r * 0.75, center.y - r * 0.22);
            painter.line_segment([tip, Pos2::new(tip.x - r * 0.35, tip.y - r * 0.2)], stroke);
            painter.line_segment([tip, Pos2::new(tip.x + r * 0.05, tip.y - r * 0.42)], stroke);
        }
        IconKind::Folder => {
            let rect = Rect::from_center_size(
                Pos2::new(center.x, center.y + r * 0.12),
                Vec2::new(r * 1.8, r * 1.25),
            );
            painter.rect_stroke(rect, Rounding::same(2.0), stroke);
            let tab = Rect::from_min_size(
                Pos2::new(rect.min.x, rect.min.y - r * 0.32),
                Vec2::new(r * 0.75, r * 0.35),
            );
            painter.rect_filled(tab, Rounding::same(1.5), color);
        }
        IconKind::File => {
            let rect = Rect::from_center_size(center, Vec2::new(r * 1.35, r * 1.75));
            painter.rect_stroke(rect, Rounding::same(2.0), stroke);
            painter.line_segment(
                [Pos2::new(rect.min.x + 3.0, center.y - 2.0), Pos2::new(rect.max.x - 3.0, center.y - 2.0)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(rect.min.x + 3.0, center.y + 3.0), Pos2::new(rect.max.x - 5.0, center.y + 3.0)],
                stroke,
            );
        }
        IconKind::Back => {
            let left = Pos2::new(center.x - r * 0.65, center.y);
            let right = Pos2::new(center.x + r * 0.65, center.y);
            painter.line_segment([left, right], stroke);
            painter.line_segment([left, Pos2::new(left.x + r * 0.55, left.y - r * 0.55)], stroke);
            painter.line_segment([left, Pos2::new(left.x + r * 0.55, left.y + r * 0.55)], stroke);
        }
        IconKind::Thermometer => {
            painter.line_segment(
                [Pos2::new(center.x, center.y - r * 0.85), Pos2::new(center.x, center.y + r * 0.35)],
                Stroke::new((size * 0.16).max(2.2), color),
            );
            painter.circle_filled(Pos2::new(center.x, center.y + r * 0.55), r * 0.38, color);
        }
        IconKind::Shield => {
            let pts = vec![
                Pos2::new(center.x, center.y - r * 0.9),
                Pos2::new(center.x + r * 0.78, center.y - r * 0.45),
                Pos2::new(center.x + r * 0.65, center.y + r * 0.35),
                Pos2::new(center.x, center.y + r * 0.92),
                Pos2::new(center.x - r * 0.65, center.y + r * 0.35),
                Pos2::new(center.x - r * 0.78, center.y - r * 0.45),
                Pos2::new(center.x, center.y - r * 0.9),
            ];
            painter.add(Shape::line(pts, stroke));
        }
        IconKind::Palette => {
            painter.circle_filled(center, r * 0.75, color);
            painter.circle_stroke(center, r * 0.95, Stroke::new(1.5_f32, Color32::WHITE));
        }
        IconKind::Bell => {
            let dome = [
                Pos2::new(center.x - r * 0.65, center.y + r * 0.42),
                Pos2::new(center.x - r * 0.48, center.y - r * 0.12),
                Pos2::new(center.x - r * 0.30, center.y - r * 0.62),
                Pos2::new(center.x, center.y - r * 0.78),
                Pos2::new(center.x + r * 0.30, center.y - r * 0.62),
                Pos2::new(center.x + r * 0.48, center.y - r * 0.12),
                Pos2::new(center.x + r * 0.65, center.y + r * 0.42),
            ];
            painter.add(Shape::line(dome.to_vec(), stroke));
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.75, center.y + r * 0.42),
                    Pos2::new(center.x + r * 0.75, center.y + r * 0.42),
                ],
                stroke,
            );
            painter.circle_filled(
                Pos2::new(center.x, center.y + r * 0.72),
                (size * 0.095).max(1.6),
                color,
            );
        }
    }
}

pub fn card(ui: &mut Ui, pal: &Palette, add_contents: impl FnOnce(&mut Ui)) {
    Frame::none()
        .fill(pal.surface)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .rounding(Rounding::same(16.0))
        .inner_margin(Margin::symmetric(14.0, 12.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        });
}

pub fn section_header(ui: &mut Ui, icon: IconKind, title: &str, pal: &Palette) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
        draw_icon(ui.painter(), rect.center(), 17.0, icon, pal.accent);
        ui.label(
            egui::RichText::new(title)
                .size(14.5)
                .strong()
                .color(pal.text),
        );
    });
}

pub fn material_switch(ui: &mut Ui, on: bool, accent: Color32, pal: &Palette) -> Response {
    let desired = Vec2::new(46.0, 26.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    if ui.is_rect_visible(rect) {
        let track_color = if on {
            accent.gamma_multiply(0.35)
        } else {
            pal.surface_hi
        };
        let border_color = if on { accent } else { pal.border };
        let thumb_color = if on { accent } else { pal.text_dim };

        let r = rect.height() * 0.5;
        ui.painter().rect_filled(rect, Rounding::same(r), track_color);
        ui.painter()
            .rect_stroke(rect, Rounding::same(r), Stroke::new(1.2_f32, border_color));

        let cx = if on {
            rect.max.x - r
        } else {
            rect.min.x + r
        };
        ui.painter()
            .circle_filled(Pos2::new(cx, rect.center().y), r - 4.0, thumb_color);
    }
    resp
}

pub fn setting_row(
    ui: &mut Ui,
    title: &str,
    subtitle: &str,
    value_text: &str,
    pal: &Palette,
) -> bool {
    let w = ui.available_width();
    let h = if subtitle.is_empty() { 44.0 } else { 54.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());

    if ui.is_rect_visible(rect) {
        let bg = if resp.is_pointer_button_down_on() {
            pal.accent.gamma_multiply(0.18)
        } else if resp.hovered() {
            pal.surface_hi
        } else {
            Color32::from_rgb(20, 24, 32)
        };
        ui.painter().rect_filled(rect, Rounding::same(12.0), bg);
        ui.painter()
            .rect_stroke(rect, Rounding::same(12.0), Stroke::new(1.0_f32, pal.border));

        let left_x = rect.min.x + 12.0;
        if subtitle.is_empty() {
            ui.painter().text(
                Pos2::new(left_x, rect.center().y),
                Align2::LEFT_CENTER,
                title,
                FontId::proportional(13.5),
                pal.text,
            );
        } else {
            ui.painter().text(
                Pos2::new(left_x, rect.center().y - 9.0),
                Align2::LEFT_CENTER,
                title,
                FontId::proportional(13.5),
                pal.text,
            );
            ui.painter().text(
                Pos2::new(left_x, rect.center().y + 10.0),
                Align2::LEFT_CENTER,
                subtitle,
                FontId::proportional(11.0),
                pal.text_dim,
            );
        }

        // Value pill on right
        let pill_txt = format!("{}  ›", value_text);
        let galley = ui
            .painter()
            .layout_no_wrap(pill_txt, FontId::proportional(12.5), pal.accent);
        let pill_w = (galley.size().x + 18.0).max(60.0);
        let pill_rect = Rect::from_min_size(
            Pos2::new(rect.max.x - pill_w - 10.0, rect.center().y - 14.0),
            Vec2::new(pill_w, 28.0),
        );
        ui.painter()
            .rect_filled(pill_rect, Rounding::same(8.0), pal.accent.gamma_multiply(0.14));
        ui.painter().rect_stroke(
            pill_rect,
            Rounding::same(8.0),
            Stroke::new(1.0_f32, pal.accent.gamma_multiply(0.45)),
        );
        ui.painter().galley(
            Pos2::new(
                pill_rect.center().x - galley.size().x * 0.5,
                pill_rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            pal.accent,
        );
    }
    resp.clicked()
}

pub fn metric_bar(
    ui: &mut Ui,
    label: &str,
    right_text: &str,
    frac: f32,
    color: Color32,
    pal: &Palette,
) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).size(12.0).color(pal.text_dim));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(egui::RichText::new(right_text).size(12.0).strong().color(pal.text));
        });
    });
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 8.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter()
            .rect_filled(rect, Rounding::same(4.0), pal.surface_hi);
        let f = frac.clamp(0.0, 1.0);
        if f > 0.005 {
            let fill = Rect::from_min_size(rect.min, Vec2::new((rect.width() * f).max(6.0), rect.height()));
            ui.painter().rect_filled(fill, Rounding::same(4.0), color);
        }
    }
}

pub fn sparkline(
    ui: &mut Ui,
    values: &[f32],
    min_v: f32,
    max_v: f32,
    height: f32,
    color: Color32,
    pal: &Palette,
) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, height), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    ui.painter()
        .rect_filled(rect, Rounding::same(10.0), Color32::from_rgb(10, 13, 18));
    ui.painter()
        .rect_stroke(rect, Rounding::same(10.0), Stroke::new(1.0_f32, pal.border));

    // Subtle horizontal guide lines
    for i in 1..3 {
        let y = rect.min.y + rect.height() * (i as f32 / 3.0);
        ui.painter().line_segment(
            [Pos2::new(rect.min.x + 4.0, y), Pos2::new(rect.max.x - 4.0, y)],
            Stroke::new(0.6_f32, pal.border.gamma_multiply(0.6)),
        );
    }

    if values.len() < 2 {
        return;
    }

    let inner = rect.shrink2(Vec2::new(6.0, 8.0));
    let span = (max_v - min_v).max(1.0);
    let step_x = inner.width() / (values.len() - 1) as f32;

    let mut pts = Vec::with_capacity(values.len());
    for (i, &v) in values.iter().enumerate() {
        let norm = ((v - min_v) / span).clamp(0.0, 1.0);
        let x = inner.min.x + i as f32 * step_x;
        let y = inner.max.y - norm * inner.height();
        pts.push(Pos2::new(x, y));
    }

    // Translucent area fill using guaranteed-convex trapezoids per segment
    let fill_col = color.gamma_multiply(0.18);
    for pair in pts.windows(2) {
        let p0 = pair[0];
        let p1 = pair[1];
        let b1 = Pos2::new(p1.x, inner.max.y);
        let b0 = Pos2::new(p0.x, inner.max.y);
        ui.painter()
            .add(Shape::convex_polygon(vec![p0, p1, b1, b0], fill_col, Stroke::NONE));
    }

    ui.painter().add(Shape::line(pts.clone(), Stroke::new(2.0_f32, color)));

    if let Some(&last) = pts.last() {
        ui.painter().circle_filled(last, 3.6, color);
        ui.painter()
            .circle_stroke(last, 5.5, Stroke::new(1.2_f32, color.gamma_multiply(0.45)));
    }
}

pub fn stat_box(
    ui: &mut Ui,
    label: &str,
    value: &str,
    sub: &str,
    accent: Color32,
    pal: &Palette,
) {
    Frame::none()
        .fill(pal.surface_hi)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .rounding(Rounding::same(12.0))
        .inner_margin(Margin::symmetric(10.0, 8.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(egui::RichText::new(label).size(11.0).color(pal.text_dim));
            ui.label(egui::RichText::new(value).size(17.0).strong().color(accent));
            if !sub.is_empty() {
                ui.label(egui::RichText::new(sub).size(10.5).color(pal.text_dim));
            }
        });
}

pub fn pill_button(
    ui: &mut Ui,
    text: &str,
    selected: bool,
    accent: Color32,
    pal: &Palette,
) -> bool {
    let fill = if selected {
        accent.gamma_multiply(0.24)
    } else {
        pal.surface_hi
    };
    let stroke = if selected {
        Stroke::new(1.2_f32, accent)
    } else {
        Stroke::new(1.0_f32, pal.border)
    };
    let txt_col = if selected { accent } else { pal.text };
    let btn = egui::Button::new(egui::RichText::new(text).size(12.5).color(txt_col))
        .fill(fill)
        .stroke(stroke)
        .rounding(Rounding::same(10.0));
    ui.add(btn).clicked()
}
