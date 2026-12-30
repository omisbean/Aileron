//! The few controls the app uses.
use crate::{icons, look::*};
use egui::{self, *};
use std::{cell::RefCell, collections::HashMap};

/// For big numbers: a weight between Lato's Light and Regular. It only knows digits, signs and units.
pub fn digits(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("digits".into()))
}
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}
pub fn plain(size: f32) -> FontId {
    FontId::proportional(size)
}
pub fn txt(s: impl Into<String>, size: f32) -> RichText {
    RichText::new(s).size(size).color(look().ink)
}
pub fn sub(s: impl Into<String>) -> RichText {
    RichText::new(s).size(13.5).color(look().sub)
}

/// Icons as the graphics card has them. Each is sent there the first time it is drawn.
#[derive(Default)]
pub struct Icons(RefCell<HashMap<&'static str, TextureHandle>>);

impl Icons {
    /// The logo as in the taskbar, on its black tile.
    pub fn logo(&self, p: &Painter, r: Rect) {
        p.rect_filled(r, r.width() * 0.22, Color32::BLACK);
        self.picture(p, "logo", icons::LOGO, r.center(), r.width() * 0.8, Color32::WHITE);
    }
    pub fn paint(&self, p: &Painter, name: &str, center: Pos2, size: f32, color: Color32) {
        let (name, png) = icons::find(name);
        self.picture(p, name, png, center, size, color);
    }
    fn picture(&self, p: &Painter, name: &'static str, png: &[u8], center: Pos2, size: f32, color: Color32) {
        let mut known = self.0.borrow_mut();
        let picture = known.entry(name).or_insert_with(|| {
            let i = image::load_from_memory(png).expect("bundled icon").to_rgba8();
            let size = [i.width() as usize, i.height() as usize];
            p.ctx().load_texture(name, ColorImage::from_rgba_unmultiplied(size, i.as_raw()), TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear)))
        });
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        p.image(picture.id(), Rect::from_center_size(center, Vec2::splat(size)), uv, color);
    }
}

pub fn fonts(ctx: &Context) {
    let mut f = FontDefinitions::default();
    let all = [
        ("lato", include_bytes!("../assets/Lato-Regular.ttf").as_slice()),
        ("digits", include_bytes!("../assets/Digits.ttf")),
        ("bold", include_bytes!("../assets/Lato-Bold.ttf")),
    ];
    for (n, b) in all {
        f.font_data.insert(n.into(), FontData::from_static(b).into());
        f.families.insert(FontFamily::Name(n.into()), vec![n.into(), "lato".into()]);
    }
    f.families.insert(FontFamily::Proportional, vec!["lato".into()]);
    ctx.set_fonts(f);
    ctx.all_styles_mut(|s| {
        s.text_styles.insert(TextStyle::Body, plain(15.0));
        s.text_styles.insert(TextStyle::Button, plain(15.0));
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(12.0, 7.0);
        s.spacing.interact_size.y = 34.0;
        s.interaction.selectable_labels = false;
        s.spacing.menu_margin = 7.into();
        s.spacing.scroll = style::ScrollStyle { bar_width: 6.0, dormant_handle_opacity: 0.2, active_handle_opacity: 0.35, interact_handle_opacity: 0.5, ..style::ScrollStyle::floating() };
    });
}

/// Text that ends in … when it is wider than `width`.
pub fn clipped(p: &Painter, at: Pos2, anchor: Align2, text: &str, font: FontId, color: Color32, width: f32) -> Rect {
    let mut job = text::LayoutJob::simple_singleline(text.into(), font, color);
    job.wrap = text::TextWrapping::truncate_at_width(width.max(10.0));
    let g = p.layout_job(job);
    let r = anchor.anchor_size(at, g.size());
    p.galley(r.min, g, color);
    r
}

/// A panel around whatever is put in it, as wide as there is room.
pub fn panel<R>(ui: &mut Ui, pad: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let under = ui.painter().add(Shape::Noop);
    let r = Frame::new().inner_margin(pad).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.vertical(add).inner
    });
    // Its size is only known now, so it goes into the place kept for it.
    let mut shapes = vec![];
    look().panel_shapes(r.response.rect, &mut shapes);
    ui.painter().set(under, Shape::Vec(shapes));
    r.inner
}

pub fn line(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, look().line);
}

/// A row in the menu or in a list. `used` puts a dot at its end.
pub fn entry(ui: &mut Ui, icons: &Icons, icon: Option<&str>, on: bool, title: &str, used: bool) -> bool {
    let l = look();
    let (r, res) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    res.widget_info(|| WidgetInfo::selected(Role::Button, true, on, title));
    let p = ui.painter();
    if on {
        l.picked(p, r, 12.0);
    } else if res.hovered() {
        p.rect_filled(r, 12.0, l.hover);
    }
    if res.has_focus() {
        l.focus(p, r, 12.0);
    }
    let color = if on { l.ink } else { l.sub };
    let mut x = 14.0;
    if let Some(icon) = icon {
        icons.paint(p, icon, r.left_center() + vec2(23.0, 0.0), 20.0, if on { l.accent } else { l.sub });
        x = 43.0;
    }
    clipped(p, r.left_center() + vec2(x, 0.0), Align2::LEFT_CENTER, title, plain(15.0), color, r.width() - x - if used { 26.0 } else { 10.0 });
    if used {
        p.circle_filled(r.right_center() - vec2(15.0, 0.0), 3.5, l.accent);
    }
    res.clicked()
}

/// A row of choices with one picked. Returns true when the pick changes.
pub fn seg<T: PartialEq + Copy>(ui: &mut Ui, options: &[(T, &str)], value: &mut T) -> bool {
    let l = look();
    let font = plain(14.5);
    let widths: Vec<f32> = options.iter().map(|o| ui.painter().layout_no_wrap(o.1.into(), font.clone(), l.ink).size().x + 26.0).collect();
    let (rect, _) = ui.allocate_exact_size(vec2(widths.iter().sum::<f32>() + 6.0, 36.0), Sense::hover());
    ui.painter().rect_filled(rect, 12.0, l.field);
    let (mut x, mut changed) = (rect.left() + 3.0, false);
    for (i, (o, w)) in options.iter().zip(widths).enumerate() {
        let r = Rect::from_min_size(pos2(x, rect.top() + 3.0), vec2(w, 30.0));
        x += w;
        let res = ui.interact(r, ui.scope_id().with(("seg", rect.min.x as i32, rect.min.y as i32, i)), Sense::click());
        let on = *value == o.0;
        res.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, o.1));
        let p = ui.painter();
        if on {
            l.picked(p, r, 9.5);
        }
        if res.has_focus() {
            l.focus(p, r.shrink(2.0), 8.0);
        }
        p.text(r.center(), Align2::CENTER_CENTER, o.1, font.clone(), if on || res.hovered() { l.ink } else { l.sub });
        if res.clicked() && !on {
            *value = o.0;
            changed = true;
        }
    }
    changed
}

pub fn switch(ui: &mut Ui, label: &str, on: &mut bool) -> bool {
    let l = look();
    let (r, res) = ui.allocate_exact_size(vec2(44.0, 26.0), Sense::click());
    res.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *on, label));
    if res.clicked() {
        *on = !*on;
    }
    let t = ui.ctx().animate_bool(res.id, *on);
    let p = ui.painter();
    p.rect_filled(r, 13.0, l.field);
    p.rect_filled(r, 13.0, l.accent.gamma_multiply(t));
    if res.has_focus() {
        l.focus(p, r, 13.0);
    }
    knob(p, pos2(egui::lerp(r.left() + 13.0..=r.right() - 13.0, t), r.center().y), 9.5);
    res.clicked()
}

fn knob(p: &Painter, at: Pos2, radius: f32) {
    p.circle_filled(at + vec2(0.0, 1.0), radius + 0.8, Color32::from_black_alpha(34));
    p.circle_filled(at, radius, Color32::from_rgb(250, 252, 255));
}

/// A slider in steps. Returns true once the user lets go or uses the arrow keys, so nothing is applied mid-drag.
pub fn slider(ui: &mut Ui, label: &str, value: &mut u8, range: std::ops::RangeInclusive<u8>, step: u8, width: f32) -> bool {
    const KNOB: f32 = 9.0;
    let look = look();
    let (lo, hi) = (*range.start() as f32, *range.end() as f32);
    let (r, res) = ui.allocate_exact_size(vec2(width, 34.0), Sense::click_and_drag());
    res.widget_info(|| WidgetInfo::slider(true, *value as f64, label));
    let track = Rect::from_center_size(r.center(), vec2(width - KNOB * 2.0, 4.0));
    let start = *value;
    if let Some(p) = res.interact_pointer_pos() {
        let v = egui::remap_clamp(p.x, track.x_range(), lo..=hi);
        *value = (lo + ((v - lo) / step as f32).round() * step as f32).clamp(lo, hi) as u8;
    }
    if res.has_focus() {
        // Keep the arrow keys here instead of moving to the next control.
        ui.memory_mut(|m| m.set_focus_lock_filter(res.id, EventFilter { horizontal_arrows: true, ..Default::default() }));
        let by = ui.input(|i| i.num_presses(Key::ArrowRight) as i32 - i.num_presses(Key::ArrowLeft) as i32);
        *value = (*value as i32 + by * step as i32).clamp(lo as i32, hi as i32) as u8;
    }
    let at = pos2(egui::remap(*value as f32, lo..=hi, track.x_range()), track.center().y);
    let p = ui.painter();
    p.rect_filled(track, 2.0, look.line.lerp_to_gamma(look.sub, 0.25));
    p.rect_filled(track.with_max_x(at.x), 2.0, look.accent);
    if res.hovered() || res.dragged() {
        p.circle_filled(at, KNOB + 5.0, look.accent.gamma_multiply(0.22));
    }
    knob(p, at, KNOB);
    if res.has_focus() {
        look.focus(p, Rect::from_center_size(at, Vec2::splat(KNOB * 2.0)), KNOB);
    }
    res.drag_stopped() || res.clicked() || (*value != start && !res.dragged() && !res.is_pointer_button_down_on())
}

/// A round tick with its name next to it. Both can be clicked.
pub fn check(ui: &mut Ui, label: &str, note: &str, on: &mut bool) -> bool {
    let l = look();
    let (r, res) = ui.allocate_exact_size(vec2(210.0, 44.0), Sense::click());
    res.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *on, label));
    if res.clicked() {
        *on = !*on;
    }
    let (p, c) = (ui.painter(), r.left_center() + vec2(11.0, 0.0));
    if *on {
        p.circle_filled(c, 10.0, l.accent);
        p.line(vec![c + vec2(-4.2, 0.3), c + vec2(-1.3, 3.2), c + vec2(4.4, -3.2)], Stroke::new(1.9, if l.dark { l.main[1] } else { Color32::WHITE }));
    } else {
        p.circle_stroke(c, 9.4, Stroke::new(1.3, l.sub.gamma_multiply(if res.hovered() { 1.0 } else { 0.55 })));
    }
    if res.has_focus() {
        l.focus(p, Rect::from_center_size(c, Vec2::splat(20.0)), 10.0);
    }
    let ink = if *on { l.ink } else { l.sub };
    if note.is_empty() {
        p.text(r.left_center() + vec2(34.0, 0.0), Align2::LEFT_CENTER, label, plain(15.0), ink);
    } else {
        p.text(r.left_center() + vec2(34.0, -9.0), Align2::LEFT_CENTER, label, plain(15.0), ink);
        p.text(r.left_center() + vec2(34.0, 10.0), Align2::LEFT_CENTER, note, plain(13.0), l.sub);
    }
    res.clicked()
}

pub fn button(ui: &mut Ui, label: &str, main: bool) -> Response {
    let l = look();
    let font = if main { bold(14.5) } else { plain(14.5) };
    let w = ui.painter().layout_no_wrap(label.into(), font.clone(), l.ink).size().x + 32.0;
    let (r, res) = ui.allocate_exact_size(vec2(w, 36.0), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    let p = ui.painter();
    let near = res.hovered() && !res.is_pointer_button_down_on();
    if main {
        p.rect_filled(r, 12.0, if near { l.main[0].lerp_to_gamma(l.accent, 0.25) } else { l.main[0] });
    } else {
        l.picked(p, r, 12.0);
        if near {
            p.rect_filled(r, 12.0, l.hover);
        }
    }
    if res.has_focus() {
        l.focus(p, r, 12.0);
    }
    p.text(r.center(), Align2::CENTER_CENTER, label, font, if main { l.main[1] } else { l.ink });
    res
}

/// A quiet button that adds something to a list.
pub fn adder(ui: &mut Ui, icons: &Icons, title: &str) -> bool {
    let l = look();
    let (r, res) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(Role::Button, true, title));
    let p = ui.painter();
    if res.hovered() {
        p.rect_filled(r, 12.0, l.hover);
    }
    if res.has_focus() {
        l.focus(p, r, 12.0);
    }
    icons.paint(p, "plus", r.left_center() + vec2(21.0, 0.0), 16.0, l.sub);
    p.text(r.left_center() + vec2(36.0, 0.0), Align2::LEFT_CENTER, title, plain(15.0), l.sub);
    res.clicked()
}

/// A name the user can change. The line under it says so.
pub fn title_edit(ui: &mut Ui, text: &mut String, limit: usize, width: f32) -> bool {
    let l = look();
    let res = ui.add(TextEdit::singleline(text).font(plain(23.0)).char_limit(limit).desired_width(width).frame(Frame::NONE).margin(Margin::symmetric(0, 4)));
    let b = res.rect.left_bottom();
    let color = if res.has_focus() { l.accent } else if res.hovered() { l.sub } else { l.line };
    ui.painter().line_segment([b, pos2(b.x + width, b.y)], Stroke::new(1.2, color));
    res.changed()
}

/// The icon of a mode. A click on it opens all of them to choose from.
pub fn icon_pick(ui: &mut Ui, icons: &Icons, value: &mut String) {
    let l = look();
    let (r, res) = ui.allocate_exact_size(Vec2::splat(42.0), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Change icon"));
    let p = ui.painter();
    p.rect_filled(r, 12.0, l.field);
    if res.hovered() {
        p.rect_filled(r, 12.0, l.hover);
    }
    if res.has_focus() {
        l.focus(p, r, 12.0);
    }
    icons.paint(p, value, r.center(), 23.0, l.accent);
    Popup::menu(&res).gap(6.0).show(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(2.0);
        for some in icons::FOR_MODES.chunks(6) {
            ui.horizontal(|ui| {
                for (icon, name) in some {
                    let (r, res) = ui.allocate_exact_size(Vec2::splat(42.0), Sense::click());
                    let on = value == icon;
                    res.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, *name));
                    let p = ui.painter();
                    if on {
                        p.rect_filled(r, 10.0, l.accent.gamma_multiply(0.3));
                    } else if res.hovered() {
                        p.rect_filled(r, 10.0, l.line);
                    }
                    if res.has_focus() {
                        l.focus(p, r.shrink(2.0), 8.0);
                    }
                    icons.paint(p, icon, r.center(), 22.0, if on || res.hovered() { l.ink } else { l.sub });
                    if res.clicked() {
                        *value = icon.to_string();
                    }
                }
            });
        }
    });
}
