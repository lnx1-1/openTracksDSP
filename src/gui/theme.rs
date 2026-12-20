//! Colours, fonts, spacing and the few custom widgets every view shares.

use egui::{Align2, Color32, CornerRadius, FontFamily, FontId, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2};
use std::sync::Arc;

// surfaces, darkest first
pub const BG0: Color32 = Color32::from_rgb(0x0c, 0x0e, 0x11);
pub const BG1: Color32 = Color32::from_rgb(0x13, 0x15, 0x19);
pub const BG2: Color32 = Color32::from_rgb(0x1a, 0x1d, 0x22);
pub const BG3: Color32 = Color32::from_rgb(0x23, 0x27, 0x2e);
pub const BG4: Color32 = Color32::from_rgb(0x2d, 0x32, 0x3a);
pub const LINE: Color32 = Color32::from_rgb(0x26, 0x2a, 0x31);
pub const LINE2: Color32 = Color32::from_rgb(0x33, 0x38, 0x41);

pub const TEXT: Color32 = Color32::from_rgb(0xe4, 0xe7, 0xeb);
pub const TEXT2: Color32 = Color32::from_rgb(0xa3, 0xa9, 0xb2);
pub const TEXT3: Color32 = Color32::from_rgb(0x6c, 0x73, 0x7d);
pub const TEXT4: Color32 = Color32::from_rgb(0x4a, 0x50, 0x58);

pub const ACCENT: Color32 = Color32::from_rgb(0x5b, 0xa4, 0xf5);
pub const OK: Color32 = Color32::from_rgb(0x46, 0xc0, 0x7f);
pub const WARN: Color32 = Color32::from_rgb(0xe9, 0xa8, 0x3b);
pub const DANGER: Color32 = Color32::from_rgb(0xec, 0x55, 0x4e);
pub const MUTE: Color32 = Color32::from_rgb(0xd9, 0x5a, 0x4a);
pub const SOLO: Color32 = Color32::from_rgb(0xe3, 0xc0, 0x45);

/// identity colours of the four outputs (curves, strip headers)
pub const OUT_COLORS: [Color32; 4] = [
    Color32::from_rgb(0x5b, 0xa4, 0xf5),
    Color32::from_rgb(0x4c, 0xc9, 0xa8),
    Color32::from_rgb(0xe8, 0x9a, 0x5c),
    Color32::from_rgb(0xb9, 0x8c, 0xf0),
];
/// width of numeric fields and drop-downs in inspectors
pub const FIELD_W: f32 = 150.0;

pub const IN_COLOR: Color32 = Color32::from_rgb(0x9a, 0xa4, 0xb1);

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}
pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}
pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("tabular".into()))
}

/// System fonts when present (never bundled): Segoe UI on Windows, common sans fonts elsewhere.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let try_load = |paths: &[&str]| paths.iter().find_map(|p| std::fs::read(p).ok());
    let regular = try_load(&[
        "C:/Windows/Fonts/segoeui.ttf",
        "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/System/Library/Fonts/SFNS.ttf",
    ]);
    let semi = try_load(&[
        "C:/Windows/Fonts/seguisb.ttf",
        "/usr/share/fonts/truetype/inter/Inter-SemiBold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    ]);
    let mut prop = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    if let Some(b) = regular {
        fonts.font_data.insert("ui".into(), Arc::new(egui::FontData::from_owned(b)));
        prop.insert(0, "ui".into());
    }
    let mut semi_fam = prop.clone();
    if let Some(b) = semi {
        fonts.font_data.insert("ui-semibold".into(), Arc::new(egui::FontData::from_owned(b)));
        semi_fam.insert(0, "ui-semibold".into());
    }
    fonts.families.insert(FontFamily::Proportional, prop.clone());
    fonts.families.insert(FontFamily::Name("semibold".into()), semi_fam.clone());
    // numbers: the UI font's digits are tabular in Segoe UI; keep the same family
    fonts.families.insert(FontFamily::Name("tabular".into()), semi_fam);
    ctx.set_fonts(fonts);
}

pub fn apply_style(ctx: &egui::Context) {
    install_fonts(ctx);
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG1;
    v.window_fill = BG2;
    v.window_stroke = Stroke::new(1.0_f32, LINE2);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.extreme_bg_color = BG0;
    v.faint_bg_color = BG2;
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = ACCENT.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    v.hyperlink_color = ACCENT;
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(110) };
    v.window_shadow = v.popup_shadow;
    for (w, fill, stroke) in [
        (&mut v.widgets.noninteractive, BG2, LINE),
        (&mut v.widgets.inactive, BG3, LINE2),
        (&mut v.widgets.hovered, BG4, Color32::from_rgb(0x48, 0x50, 0x5b)),
        (&mut v.widgets.active, BG4, ACCENT),
        (&mut v.widgets.open, BG4, LINE2),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0_f32, stroke);
        w.corner_radius = CornerRadius::same(5);
        w.expansion = 0.0;
    }
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT2);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT);
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.5 };
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        use egui::TextStyle::*;
        s.text_styles.insert(Body, regular(13.5));
        s.text_styles.insert(Button, regular(13.0));
        s.text_styles.insert(Small, regular(11.0));
        s.text_styles.insert(Heading, semibold(17.0));
        s.text_styles.insert(Monospace, mono(13.0));
        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.spacing.button_padding = Vec2::new(10.0, 4.0);
        s.spacing.interact_size = Vec2::new(40.0, 26.0);
        s.spacing.slider_width = 160.0;
        s.spacing.combo_width = 120.0;
        s.interaction.tooltip_delay = 0.35;
    });
}

// ------------------------------------------------------------------ formatting

pub fn fmt_hz(f: f32) -> String {
    if f >= 1000.0 {
        let s = if f >= 10_000.0 { format!("{:.1}", f / 1000.0) } else { format!("{:.2}", f / 1000.0) };
        let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
        format!("{s} kHz")
    } else if f >= 100.0 {
        format!("{:.0} Hz", f)
    } else {
        format!("{:.1} Hz", f)
    }
}

/// compact: "1.6k", "250", "63.5"
pub fn fmt_hz_short(f: f32) -> String {
    if f >= 1000.0 {
        let s = format!("{:.1}", f / 1000.0);
        format!("{}k", s.trim_end_matches(".0"))
    } else if f >= 100.0 {
        format!("{:.0}", f)
    } else {
        format!("{:.1}", f).trim_end_matches(".0").to_string()
    }
}

pub fn fmt_db(v: f32) -> String {
    if v.abs() < 0.05 {
        "0.0 dB".into()
    } else if v > 0.0 {
        format!("+{v:.1} dB")
    } else {
        format!("\u{2212}{:.1} dB", -v)
    }
}

pub fn fmt_signed(v: f32, decimals: usize) -> String {
    if v.abs() < 0.5 * 10f32.powi(-(decimals as i32)) {
        format!("{:.*}", decimals, 0.0)
    } else if v > 0.0 {
        format!("+{v:.decimals$}")
    } else {
        format!("\u{2212}{:.*}", decimals, -v)
    }
}

// ------------------------------------------------------------------ widgets

/// Small uppercase section label.
pub fn caption(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text.to_uppercase()).font(semibold(10.5)).color(TEXT3).extra_letter_spacing(0.6));
}

pub fn paint_caption(p: &egui::Painter, pos: egui::Pos2, align: Align2, text: &str, color: Color32) -> Rect {
    p.text(pos, align, text.to_uppercase(), semibold(10.0), color)
}

/// A flat square toggle like a console button (M, S, Ø). Returns the click response.
pub fn console_button(ui: &mut Ui, label: &str, on: bool, on_color: Color32, size: Vec2, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let p = ui.painter();
    let (fill, fg, stroke) = if on {
        (on_color, Color32::from_rgb(0x10, 0x12, 0x15), on_color)
    } else if hovered {
        (BG4, TEXT, LINE2)
    } else {
        (BG3, TEXT2, LINE2)
    };
    p.rect(rect, CornerRadius::same(4), fill, Stroke::new(1.0_f32, stroke), StrokeKind::Inside);
    p.text(rect.center(), Align2::CENTER_CENTER, label, semibold(11.5), fg);
    resp.on_hover_text(tip)
}

/// Segmented control. Returns the newly chosen index if the user clicked one.
pub fn segmented(ui: &mut Ui, items: &[&str], current: usize, width: f32, height: f32) -> Option<usize> {
    // the ids come from this control's own (unique) widget id, so two controls with the same
    // labels — e.g. two Off/On switches in one window — never clash
    let (rect, base) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let p = ui.painter().clone();
    p.rect(rect, CornerRadius::same(6), BG0, Stroke::new(1.0_f32, LINE2), StrokeKind::Inside);
    let w = rect.width() / items.len() as f32;
    let mut chosen = None;
    for (i, it) in items.iter().enumerate() {
        let r = Rect::from_min_size(rect.min + Vec2::new(w * i as f32, 0.0), Vec2::new(w, height)).shrink(2.0);
        let resp = ui.interact(r, base.id.with(("seg", i)), Sense::click());
        let sel = i == current;
        if sel {
            p.rect_filled(r, CornerRadius::same(4), BG4);
        } else if resp.hovered() {
            p.rect_filled(r, CornerRadius::same(4), BG2);
        }
        p.text(r.center(), Align2::CENTER_CENTER, *it, if sel { semibold(12.0) } else { regular(12.0) }, if sel { TEXT } else { TEXT2 });
        if resp.clicked() && !sel {
            chosen = Some(i);
        }
    }
    chosen
}

/// A labelled row for the inspector: caption on the left, widget(s) on the right.
pub fn field_row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        let (r, _) = ui.allocate_exact_size(Vec2::new(78.0, 26.0), Sense::hover());
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, label, regular(12.5), TEXT3);
        add(ui);
    });
}

/// Flat text button with optional emphasis.
pub fn flat_button(ui: &mut Ui, text: &str, primary: bool) -> Response {
    let b = egui::Button::new(egui::RichText::new(text).font(if primary { semibold(12.5) } else { regular(12.5) }).color(if primary {
        Color32::from_rgb(0x0e, 0x10, 0x13)
    } else {
        TEXT
    }))
    .fill(if primary { ACCENT } else { BG3 })
    .stroke(Stroke::new(1.0_f32, if primary { ACCENT } else { LINE2 }))
    .corner_radius(CornerRadius::same(5))
    .min_size(Vec2::new(0.0, 26.0));
    ui.add(b)
}

/// Draw a thin divider line across the available width.
pub fn hairline(ui: &mut Ui) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0_f32, LINE));
}

/// How a `param_slider` maps its value onto the track.
#[derive(Clone, Copy, PartialEq)]
pub enum Scale {
    Linear,
    /// logarithmic (times: attack, release)
    Log,
}

/// A labelled horizontal fader for one parameter: label and value above, a track with a
/// filled part and a thumb below. Drag (Shift = fine), wheel = one step, double-click =
/// `default`, values snap to `step`. `fmt` formats the value. Returns true when changed.
#[allow(clippy::too_many_arguments)]
pub fn param_slider(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    label: &str,
    value: &mut f32,
    min: f32,
    max: f32,
    step: f32,
    scale: Scale,
    default: f32,
    accent: Color32,
    fmt: &dyn Fn(f32) -> String,
) -> bool {
    param_slider_ex(ui, id, label, value, min, max, step, scale, default, accent, fmt, &|t| parse_value(t, min, max))
}

/// What a typed value means: "1,5", "−12 dB", "250 ms", "1.2 s" (→ 1200), "off"/"hard" (→ min), "inf" (→ max).
pub fn parse_value(t: &str, min: f32, max: f32) -> Option<f32> {
    let l = t.trim().to_lowercase();
    if l == "off" || l == "hard" {
        return Some(min);
    }
    if l.starts_with("inf") || l.starts_with('∞') {
        return Some(max);
    }
    let v = parse_num(&l)? as f32;
    let secs = l.ends_with('s') && !l.ends_with("ms");
    Some(if secs { v * 1000.0 } else { v })
}

/// `param_slider` with its own reading of a typed value (e.g. "4:1" for a ratio step).
#[allow(clippy::too_many_arguments)]
pub fn param_slider_ex(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    label: &str,
    value: &mut f32,
    min: f32,
    max: f32,
    step: f32,
    scale: Scale,
    default: f32,
    accent: Color32,
    fmt: &dyn Fn(f32) -> String,
    input: &dyn Fn(&str) -> Option<f32>,
) -> bool {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 40.0), Sense::hover());
    let p = ui.painter().clone();
    let to_t = |v: f32| -> f32 {
        let v = v.clamp(min, max);
        match scale {
            Scale::Linear => (v - min) / (max - min),
            Scale::Log => (v.max(1e-3) / min.max(1e-3)).ln() / (max / min.max(1e-3)).ln(),
        }
    };
    let from_t = |t: f32| -> f32 {
        let t = t.clamp(0.0, 1.0);
        let v = match scale {
            Scale::Linear => min + t * (max - min),
            Scale::Log => min.max(1e-3) * (max / min.max(1e-3)).powf(t),
        };
        ((v / step).round() * step).clamp(min, max)
    };
    let track = Rect::from_min_max(egui::pos2(rect.left() + 2.0, rect.bottom() - 11.0), egui::pos2(rect.right() - 2.0, rect.bottom() - 7.0));
    let hit = Rect::from_min_max(egui::pos2(rect.left(), rect.top() + 14.0), rect.max);
    let id = ui.id().with(("pslider", id));
    let resp = ui.interact(hit, id, Sense::click_and_drag());
    let mut changed = false;
    let mut v = *value;
    // the value text: click it to type a number
    let edit_id = id.with("edit");
    let vrect = Rect::from_min_max(egui::pos2(rect.right() - 110.0, rect.top()), egui::pos2(rect.right(), rect.top() + 16.0));
    let mut editing: Option<String> = ui.data(|d| d.get_temp::<String>(edit_id));
    if editing.is_none() {
        let vresp = ui.interact(vrect, id.with("vclick"), Sense::click());
        if vresp.clicked() {
            let t = fmt(*value);
            let t = t.trim_end_matches(|c: char| c.is_alphabetic() || c == ' ').to_string();
            editing = Some(if t.is_empty() { format!("{}", *value) } else { t });
            ui.data_mut(|d| d.insert_temp(edit_id, editing.clone().unwrap()));
            ui.memory_mut(|m| m.request_focus(edit_id.with("te")));
        }
        if vresp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        vresp.on_hover_text("Click to type a value (comma or point)");
    }
    if let Some(mut buf) = editing.clone() {
        let te = egui::TextEdit::singleline(&mut buf).id(edit_id.with("te")).font(mono(12.5)).horizontal_align(egui::Align::Max).desired_width(vrect.width());
        let r = ui.put(vrect.expand2(Vec2::new(0.0, 2.0)), te);
        let (enter, esc) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
        if esc {
            ui.data_mut(|d| d.remove::<String>(edit_id));
        } else if r.lost_focus() || enter {
            if let Some(x) = input(&buf) {
                v = ((x.clamp(min, max) / step).round() * step).clamp(min, max);
            }
            ui.data_mut(|d| d.remove::<String>(edit_id));
        } else {
            ui.data_mut(|d| d.insert_temp(edit_id, buf));
        }
    }
    let editing_now = editing.is_some();
    if resp.dragged() {
        let fine = ui.input(|i| i.modifiers.shift);
        if fine {
            let t = to_t(v) + resp.drag_delta().x / track.width() * 0.15;
            // keep moving in fine mode even when one step is smaller than a pixel
            let nv = from_t(t);
            v = if nv == v && resp.drag_delta().x != 0.0 { (v + step * resp.drag_delta().x.signum()).clamp(min, max) } else { nv };
        } else if let Some(pp) = resp.interact_pointer_pos() {
            v = from_t((pp.x - track.left()) / track.width());
        }
    }
    if resp.double_clicked() {
        v = default;
    }
    if resp.hovered() {
        let dy = ui.input(|i| i.raw_scroll_delta.y);
        if dy != 0.0 {
            let k = if ui.input(|i| i.modifiers.shift) { 1.0 } else { 5.0 };
            let nv = match scale {
                Scale::Linear => v + dy.signum() * step * k,
                Scale::Log => from_t(to_t(v) + dy.signum() * 0.01 * k),
            };
            v = ((nv / step).round() * step).clamp(min, max);
        }
    }
    if (v - *value).abs() > step * 0.01 {
        *value = v;
        changed = true;
    }
    let hot = resp.hovered() || resp.dragged();
    // label and value
    p.text(egui::pos2(rect.left(), rect.top() + 8.0), Align2::LEFT_CENTER, label, regular(12.5), TEXT3);
    if !editing_now {
        p.text(egui::pos2(rect.right(), rect.top() + 8.0), Align2::RIGHT_CENTER, fmt(*value), mono(12.5), if hot { TEXT } else { TEXT2 });
    }
    // track
    p.rect_filled(track, CornerRadius::same(2), BG0);
    let t = to_t(*value);
    let x = track.left() + t * track.width();
    p.rect_filled(Rect::from_min_max(track.min, egui::pos2(x, track.max.y)), CornerRadius::same(2), accent.gamma_multiply(if hot { 0.85 } else { 0.6 }));
    // default mark
    let dx = track.left() + to_t(default) * track.width();
    p.vline(dx, (track.top() - 3.0)..=(track.bottom() + 3.0), Stroke::new(1.0_f32, TEXT4));
    let thumb = Rect::from_center_size(egui::pos2(x, track.center().y), Vec2::new(10.0, 16.0));
    p.rect(thumb, CornerRadius::same(3), if hot { TEXT } else { Color32::from_rgb(0xc9, 0xcd, 0xd3) }, Stroke::new(1.0_f32, BG0), StrokeKind::Outside);
    if hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    resp.on_hover_text("Drag (Shift = fine) · wheel = step · double-click = default");
    changed
}

/// A small round on/off switch (power symbol). Returns the response.
pub fn power_toggle(ui: &mut Ui, rect: Rect, id: impl std::hash::Hash, on: bool, color: Color32, tip: &str) -> Response {
    let resp = ui.interact(rect, ui.id().with(("pwr", id)), Sense::click());
    let p = ui.painter();
    let c = rect.center();
    let r = rect.width().min(rect.height()) / 2.0 - 1.0;
    let hot = resp.hovered();
    let (fill, fg) = if on { (color.gamma_multiply(if hot { 0.35 } else { 0.22 }), color) } else { (if hot { BG4 } else { BG3 }, if hot { TEXT2 } else { TEXT4 }) };
    p.circle(c, r, fill, Stroke::new(1.0_f32, if on { color.gamma_multiply(0.7) } else { LINE2 }));
    let rr = r * 0.48;
    // arc open at the top
    let mut arc = Vec::new();
    for i in 0..=18 {
        let a = (40.0 + 280.0 * i as f32 / 18.0_f32).to_radians() - std::f32::consts::FRAC_PI_2;
        arc.push(c + Vec2::new(rr * a.cos(), rr * a.sin()));
    }
    p.line(arc, Stroke::new(1.3_f32, fg));
    p.line_segment([c + Vec2::new(0.0, -rr - 1.5), c + Vec2::new(0.0, -rr * 0.15)], Stroke::new(1.3_f32, fg));
    resp.on_hover_text(tip)
}

/// Reads a number as people type it: "1,5", "1.5", "−3", "34 cm" all work.
pub fn parse_num(s: &str) -> Option<f64> {
    let t: String = s
        .trim()
        .replace(',', ".")
        .replace('−', "-")
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'))
        .collect();
    let t = t.trim_end_matches(['e', 'E']);
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// A number field that also takes a comma as decimal sign.
pub fn dv<'a, N: egui::emath::Numeric>(v: &'a mut N) -> egui::DragValue<'a> {
    egui::DragValue::new(v).custom_parser(parse_num)
}
