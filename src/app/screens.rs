//! What the window shows: a menu on the left, one screen next to it.
use super::*;
use crate::{look::*, widgets::*};

const MENU: [(Screen, &str, &str); 6] = [
    (Screen::Dashboard, "dash", "Dashboard"),
    (Screen::Modes, "modes", "Modes"),
    (Screen::Fans, "fan", "Fans"),
    (Screen::Storage, "ssd", "Storage"),
    (Screen::Keys, "keys", "Keys"),
    (Screen::Settings, "gear", "Settings"),
];

const GAP: f32 = 14.0;
/// The highest speed these fans reach.
const TOP_RPM: f32 = 6500.0;

fn life(d: &Drive) -> String {
    d.life_left.map_or("n/a".into(), |l| format!("{l}%"))
}
fn thousands(n: u32) -> String {
    if n >= 1000 { format!("{},{:03}", n / 1000, n % 1000) } else { n.to_string() }
}
/// Where a temperature is on a dial.
fn warmth(t: f32) -> f32 {
    ((t - 25.0) / 75.0).clamp(0.0, 1.0)
}

impl App {
    pub(super) fn window(&mut self, ui: &mut Ui) {
        let all = ui.max_rect();
        look().pane(ui.painter(), all);
        self.title_bar(ui, all);
        let body = Rect::from_min_max(all.min + vec2(16.0, 58.0), all.max - vec2(24.0, 22.0));
        self.menu(ui, body.with_max_x(body.left() + 164.0));
        let main = body.with_min_x(body.left() + 190.0);
        ui.scope_builder(UiBuilder::new().max_rect(main).id_salt(("screen", self.screen as u8)), |ui| {
            let top = ui.cursor().top();
            self.banners(ui);
            // What is left for the parts that can grow.
            let room = main.height() - (ui.cursor().top() - top);
            // The scroll bar, if there is one, stays in the margin.
            let rest = Rect::from_min_max(ui.cursor().min, main.max + vec2(16.0, 0.0));
            let mut rest = ui.new_child(UiBuilder::new().max_rect(rest));
            ScrollArea::vertical().auto_shrink(false).show(&mut rest, |ui| {
                ui.set_max_width(main.width());
                match self.screen {
                    Screen::Dashboard => self.dashboard(ui, room),
                    Screen::Modes => self.modes(ui, room),
                    Screen::Fans => self.fans(ui, room),
                    Screen::Storage => self.storage(ui, room),
                    Screen::Keys => self.keys(ui),
                    Screen::Settings => self.settings(ui),
                }
            });
        });
    }

    fn title_bar(&mut self, ui: &mut Ui, all: Rect) {
        let l = look();
        let bar = all.with_max_y(all.top() + 48.0);
        let drag = ui.interact(bar, Id::unique("title"), Sense::click_and_drag());
        if drag.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        let logo = Rect::from_center_size(bar.left_center() + vec2(41.0, 2.0), Vec2::splat(24.0));
        self.icons.logo(ui.painter(), logo);
        let name = ui.painter().text(logo.right_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, "Aileron", bold(15.0), l.ink);
        let version = ui.painter().text(name.right_center() + vec2(8.0, 0.5), Align2::LEFT_CENTER, crate::version(), plain(13.5), l.sub);
        if let Some(note) = self.hw.notice() {
            ui.painter().text(version.right_center() + vec2(18.0, 0.0), Align2::LEFT_CENTER, note, plain(13.5), l.warm);
        }
        for (i, name) in ["Close", "Minimize"].into_iter().enumerate() {
            let r = Rect::from_center_size(bar.right_center() - vec2(38.0 + 38.0 * i as f32, -2.0), vec2(34.0, 30.0));
            let res = ui.interact(r, Id::unique(name), Sense::click());
            res.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
            if res.hovered() {
                ui.painter().rect_filled(r, 10.0, l.pick);
            }
            if res.has_focus() {
                l.focus(ui.painter(), r, 10.0);
            }
            let (c, s) = (r.center(), Stroke::new(1.4, if res.hovered() { l.ink } else { l.sub }));
            if i == 0 {
                ui.painter().line_segment([c + vec2(-4.5, -4.5), c + vec2(4.5, 4.5)], s);
                ui.painter().line_segment([c + vec2(4.5, -4.5), c + vec2(-4.5, 4.5)], s);
            } else {
                ui.painter().line_segment([c + vec2(-5.0, 0.0), c + vec2(5.0, 0.0)], s);
            }
            if res.clicked() {
                ui.ctx().send_viewport_cmd(if i == 0 { ViewportCommand::Close } else { ViewportCommand::Minimized(true) });
            }
        }
    }

    fn menu(&mut self, ui: &mut Ui, side: Rect) {
        for (i, (screen, icon, label)) in MENU.into_iter().enumerate() {
            // Settings sits apart, at the bottom.
            let y = if screen == Screen::Settings { side.bottom() - 40.0 } else { side.top() + 45.0 * i as f32 };
            let r = Rect::from_min_size(pos2(side.left(), y), vec2(side.width(), 40.0));
            let mut go = false;
            ui.scope_builder(UiBuilder::new().max_rect(r).id_salt(label), |ui| go = entry(ui, &self.icons, Some(icon), self.screen == screen, label, false));
            if go {
                self.go(screen);
            }
        }
    }

    /// The name of a screen, with whatever belongs next to it on the right.
    fn heading(ui: &mut Ui, title: &str, note: &str, right: impl FnOnce(&mut Ui)) {
        let l = look();
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), if note.is_empty() { 40.0 } else { 54.0 }), Sense::hover());
        let name = ui.painter().text(r.min + vec2(2.0, 16.0), Align2::LEFT_CENTER, title, plain(27.0), l.ink);
        if !note.is_empty() {
            clipped(ui.painter(), r.min + vec2(3.0, 43.0), Align2::LEFT_CENTER, note, plain(14.0), l.sub, r.width() - 6.0);
        }
        at_right(ui, r.with_min_x(name.right() + 20.0).with_max_y(r.top() + 38.0), right);
        ui.add_space(8.0);
    }

    fn banners(&mut self, ui: &mut Ui) {
        if let Some(mux) = self.restart_for {
            let name = self.cfg.mode(self.cfg.active).map_or("", |m| &m.name).to_string();
            let to = if mux == Mux::Nvidia { "NVIDIA only" } else { "Optimus" };
            match self.notice(ui, &format!("{name} is on. The GPU switch to {to} finishes after a restart."), &["Switch and restart", "Later"]) {
                Some(0) => match self.hw.apply(Change::Mux(mux)) {
                    Ok(()) => self.restart_for = None,
                    Err(e) => self.message = Some(e),
                },
                Some(_) => self.restart_for = None,
                None => {}
            }
        }
        if let Some(m) = self.message.clone() && self.notice(ui, &m, &["Dismiss"]).is_some() {
            self.message = None;
        }
    }

    /// A strip with something to know or to decide. Returns the pressed button.
    fn notice(&self, ui: &mut Ui, text: &str, buttons: &[&str]) -> Option<usize> {
        let l = look();
        let room = ui.available_width() - 60.0 - buttons.iter().map(|b| ui.painter().layout_no_wrap((*b).into(), bold(14.5), l.ink).size().x + 42.0).sum::<f32>();
        let g = ui.painter().layout(text.into(), plain(14.5), l.ink, room);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), (g.size().y + 28.0).max(54.0)), Sense::hover());
        l.panel(ui.painter(), r);
        ui.painter().circle_filled(pos2(r.left() + 22.0, r.center().y), 4.0, l.warm);
        ui.painter().galley(pos2(r.left() + 38.0, r.center().y - g.size().y / 2.0), g, l.ink);
        let mut pressed = None;
        at_right(ui, r.shrink2(vec2(9.0, 0.0)), |ui| {
            for (i, b) in buttons.iter().enumerate() {
                if button(ui, b, i == 0 && *b != "Dismiss").clicked() {
                    pressed = Some(i);
                }
            }
        });
        ui.add_space(GAP);
        pressed
    }

    // --- Dashboard ---

    fn dashboard(&mut self, ui: &mut Ui, room: f32) {
        let mut picked = None;
        Self::heading(ui, "Dashboard", "", |ui| {
            let modes: Vec<(u32, &str)> = self.cfg.modes.iter().take(5).map(|m| (m.id, m.name.as_str())).collect();
            let mut id = self.cfg.active;
            if seg(ui, &modes, &mut id) {
                picked = Some(id);
            }
        });
        if let Some(id) = picked {
            self.use_mode(id);
        }
        ui.add_space(4.0);
        let l = look();
        let n = &self.now;
        let foot = 118.0;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), (room - 58.0 - GAP - foot - 6.0).clamp(300.0, 470.0)), Sense::hover());
        l.panel(ui.painter(), r);
        let curve = match self.cfg.fan_curve() {
            Some(c) if self.cfg.fan(c.id).is_some() => c.name.as_str(),
            Some(_) => "Waiting for the check",
            None => "Left as they are",
        };
        let rpm = n.rpm[0].max(n.rpm[1]);
        let dials = [
            ("CPU", format!("{}% load", n.cpu_load), warmth(n.cpu_temp), n.cpu_temp >= 90.0, self.temp(n.cpu_temp), ""),
            ("GPU", n.gpu_load.map_or("Asleep".into(), |g| format!("{g}% load")), warmth(n.gpu_temp), n.gpu_temp >= 85.0, self.temp(n.gpu_temp), ""),
            ("Fans", curve.to_string(), rpm as f32 / TOP_RPM, false, thousands(rpm), "rpm"),
        ];
        let w = r.width() / 3.0;
        for (i, (name, note, part, hot, number, unit)) in dials.iter().enumerate() {
            let slot = Rect::from_min_size(pos2(r.left() + w * i as f32, r.top()), vec2(w, r.height()));
            big_dial(ui.painter(), slot, name, note, *part, *hot, number, unit);
        }

        ui.add_space(GAP - 6.0);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), foot), Sense::hover());
        let w = (r.width() - GAP * 2.0) / 3.0;
        let charge = match self.cfg.mode(self.cfg.active).and_then(|m| m.charge.get()) {
            Some(p) if p < 100 => format!(", stops at {p}%"),
            _ => String::new(),
        };
        let worst = self.drives.iter().filter_map(|d| d.life_left).min();
        let drives = if self.drives.is_empty() { "Reading" } else if worst.is_none() { "No life readings" } else if self.drives.iter().all(|d| d.healthy) { "All healthy" } else { "One needs attention" };
        let small = [
            ("Memory", format!("{}%", n.mem_used), "in use".to_string(), n.mem_used as f32 / 100.0),
            ("Battery", format!("{}%", n.battery), format!("{}{charge}", if n.plugged_in { "Plugged in" } else { "On battery" }), n.battery as f32 / 100.0),
            ("Drives", worst.map_or("n/a".into(), |w| format!("{w}%")), drives.to_string(), worst.unwrap_or(0) as f32 / 100.0),
        ];
        for (i, (name, number, note, part)) in small.iter().enumerate() {
            let c = Rect::from_min_size(pos2(r.left() + (w + GAP) * i as f32, r.top()), vec2(w, foot));
            let p = ui.painter();
            l.panel(p, c);
            p.text(c.min + vec2(22.0, 27.0), Align2::LEFT_CENTER, name, plain(14.5), l.sub);
            let end = p.text(c.min + vec2(21.0, 62.0), Align2::LEFT_CENTER, number, digits(34.0), l.ink).right();
            clipped(p, pos2(end + 10.0, c.top() + 69.0), Align2::LEFT_CENTER, note, plain(13.5), l.sub, c.right() - end - 28.0);
            let track = Rect::from_min_max(pos2(c.left() + 22.0, c.bottom() - 23.0), pos2(c.right() - 22.0, c.bottom() - 20.0));
            p.rect_filled(track, 1.5, l.line);
            p.rect_filled(track.with_max_x(track.left() + track.width() * part.clamp(0.0, 1.0)), 1.5, l.accent);
        }
    }

    // --- Modes ---

    fn modes(&mut self, ui: &mut Ui, room: f32) {
        if self.cfg.mode(self.edit).is_none() {
            self.edit = self.cfg.active;
        }
        Self::heading(ui, "Modes", "", |_| {});
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(186.0);
                ui.spacing_mut().item_spacing.y = 5.0;
                ScrollArea::vertical().max_height(480.0).show(ui, |ui| {
                    for m in &self.cfg.modes {
                        if entry(ui, &self.icons, Some(&m.icon), m.id == self.edit, &m.name, m.id == self.cfg.active) {
                            self.edit = m.id;
                        }
                    }
                    if adder(ui, &self.icons, "New mode") {
                        self.edit = self.cfg.add_mode();
                        self.changed();
                    }
                });
            });
            ui.add_space(GAP - 8.0);
            // Six rows share what the heading and the name leave.
            panel(ui, 24.0, |ui| self.mode(ui, ((room - 262.0) / 6.0).clamp(48.0, 62.0)));
        });
    }

    fn mode(&mut self, ui: &mut Ui, high: f32) {
        let active = self.edit == self.cfg.active;
        let Some(mut m) = self.cfg.mode(self.edit).cloned() else { return };
        let before = m.clone();
        let planned = plan(&self.cfg, self.edit);
        // A slider counts once it is let go.
        let (mut sliding, mut released) = (false, false);
        ui.horizontal(|ui| {
            icon_pick(ui, &self.icons, &mut m.icon);
            ui.add_space(6.0);
            title_edit(ui, &mut m.name, 28, (ui.available_width() - 300.0).max(140.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, if active { "Apply again" } else { "Use now" }, !active).clicked() {
                    self.use_mode(self.edit);
                }
                if button(ui, "Duplicate", false).clicked() && let Some(id) = self.cfg.duplicate_mode(self.edit) {
                    self.edit = id;
                    self.changed();
                }
                if !active && button(ui, "Delete", false).clicked() {
                    self.cfg.delete_mode(m.id);
                    self.changed();
                }
            });
        });
        ui.add_space(12.0);
        let curves: Vec<(u32, String)> = self.cfg.curves.iter().map(|c| (c.id, c.name.clone())).collect();
        row(ui, high, "Fans", if self.cfg.fan(m.fan.value).is_some() { "" } else { "Waits for the check in Fans" }, &mut m.fan.on, |ui| choose(ui, &curves, &mut m.fan.value));
        row(ui, high, "Power mode", "", &mut m.power.on, |ui| {
            seg(ui, &[(Power::Efficiency, "Efficiency"), (Power::Balanced, "Balanced"), (Power::Performance, "Performance")], &mut m.power.value);
        });
        row(ui, high, "Charge limit", "", &mut m.charge.on, |ui| {
            let mut full = m.charge.value == 100;
            if seg(ui, &[(true, "Full"), (false, "Limit")], &mut full) {
                m.charge.value = if full { 100 } else { 80 };
            }
            if !full {
                ui.add_space(6.0);
                let was = m.charge.value;
                released = slider(ui, "Charge limit", &mut m.charge.value, 60..=95, 5, 200.0);
                sliding = m.charge.value != was && !released;
                ui.label(txt(format!("{}%", m.charge.value), 16.0));
            }
        });
        row(ui, high, "Display output", "", &mut m.display.on, |ui| {
            seg(ui, &[(Display::Laptop, "Laptop"), (Display::Duplicate, "Duplicate"), (Display::Extend, "Extend"), (Display::External, "External")], &mut m.display.value);
        });
        row(ui, high, "GPU MUX switch", if self.now.mux.is_some() { "Finishes after a restart" } else { "Not connected yet" }, &mut m.mux.on, |ui| {
            seg(ui, &[(Mux::Optimus, "Optimus"), (Mux::Nvidia, "NVIDIA only")], &mut m.mux.value);
        });
        row(ui, high, "Pop-outs", "", &mut m.osd.on, |ui| {
            seg(ui, &[(true, "On"), (false, "Off")], &mut m.osd.value);
        });
        if self.cfg.mode(m.id).is_none() {
            return;
        }
        if sliding {
            if let Some(slot) = self.cfg.mode_mut(m.id) {
                *slot = m;
            }
            self.charge_from.get_or_insert(planned);
            self.changed();
        } else if m != before || released && self.charge_from.is_some() {
            let planned = self.charge_from.take().unwrap_or(planned);
            let only_looks = m != before && Mode { name: before.name.clone(), icon: before.icon.clone(), ..m.clone() } == before;
            if active && m.osd != before.osd && let Some(on) = m.osd.get() {
                self.cfg.settings.popouts = on;
            }
            if let Some(slot) = self.cfg.mode_mut(m.id) {
                *slot = m;
            }
            if active && !only_looks { self.apply_edit(&planned) } else { self.changed() }
        }
    }

    // --- Fans ---

    fn fans(&mut self, ui: &mut Ui, room: f32) {
        if self.cfg.curve(self.curve).is_none() {
            self.curve = NORMAL;
        }
        Self::heading(ui, "Fans", "", |_| {});
        let top = ui.cursor().top();
        self.fan_check(ui);
        let room = room - 54.0 - (ui.cursor().top() - top);
        let in_use = self.cfg.fan_curve().map(|c| c.id).filter(|id| self.cfg.fan(*id).is_some());
        let (mut picked, mut copy) = (None, false);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(186.0);
                ui.spacing_mut().item_spacing.y = 5.0;
                ScrollArea::vertical().max_height(room).show(ui, |ui| {
                    for own in [false, true] {
                        if own {
                            ui.add_space(6.0);
                            line(ui);
                            ui.add_space(6.0);
                        }
                        for c in self.cfg.curves.iter().filter(|c| c.builtin != own) {
                            if entry(ui, &self.icons, None, c.id == self.curve, &c.name, in_use == Some(c.id)) {
                                picked = Some(c.id);
                            }
                        }
                    }
                    copy = adder(ui, &self.icons, "New curve");
                });
            });
            ui.add_space(GAP - 8.0);
            panel(ui, 24.0, |ui| copy |= self.curve_card(ui, room - 48.0));
        });
        if copy {
            self.copy_curve();
        }
        if let Some(id) = picked {
            self.pick_fan(id);
        }
    }

    /// Returns true if the user wants a copy.
    fn curve_card(&mut self, ui: &mut Ui, room: f32) -> bool {
        let l = look();
        let builtin = self.cfg.curve(self.curve).is_some_and(|c| c.builtin);
        let mut copy = false;
        ui.horizontal(|ui| {
            ui.set_height(38.0);
            if builtin {
                ui.label(txt(self.cfg.curve(self.curve).map_or("", |c| &c.name), 23.0));
            } else if let Some(c) = self.cfg.curve_mut(self.curve) && title_edit(ui, &mut c.name, 24, 260.0) {
                self.changed();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if builtin {
                    copy = button(ui, "Copy and edit", false).clicked();
                }
                if !builtin {
                    ui.label(sub(if self.cfg.settings.fan_floor { "Drag a point. The fans never go below 25%." } else { "Drag a point to move it" }));
                }
            });
        });
        ui.add_space(10.0);
        self.graph(ui, !builtin, (room - 38.0 - 26.0 - 62.0).clamp(240.0, 460.0));
        ui.add_space(12.0);
        let duty = self.cfg.curve(self.curve).map_or(0.0, |c| c.duty_at(self.now.cpu_temp));
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
        let numbers = [(format!("{duty:.0}%"), format!("at {}", self.temp(self.now.cpu_temp))), (thousands(self.now.rpm[0]), "Fan 1 rpm".into()), (thousands(self.now.rpm[1]), "Fan 2 rpm".into())];
        for (i, (v, what)) in numbers.iter().enumerate() {
            let x = r.left() + 2.0 + 112.0 * i as f32;
            ui.painter().text(pos2(x, r.top() + 13.0), Align2::LEFT_CENTER, v, digits(26.0), l.ink);
            ui.painter().text(pos2(x, r.top() + 37.0), Align2::LEFT_CENTER, what, plain(13.5), l.sub);
        }
        let users: Vec<&str> = self.cfg.modes.iter().filter(|m| m.fan.get() == Some(self.curve)).map(|m| m.name.as_str()).collect();
        if !users.is_empty() {
            clipped(ui.painter(), pos2(r.right(), r.top() + 37.0), Align2::RIGHT_CENTER, &format!("Used by {}", users.join(", ")), plain(13.5), l.sub, r.width() - 350.0);
        }
        copy
    }

    /// Own curves are only used once the fans were seen to follow one.
    fn fan_check(&mut self, ui: &mut Ui) {
        if self.cfg.settings.fans_checked || self.cfg.curve(self.curve).is_none_or(|c| c.builtin) && self.checking.is_none() {
            return;
        }
        match self.checking.clone() {
            Some(now) => _ = self.notice(ui, &format!("Checking the fans. {now}"), &[]),
            None => {
                if self.notice(ui, "Your own curves need one check first. It runs the fans fast for a few seconds to see that they follow.", &["Check the fans"]).is_some() {
                    self.start_check();
                }
            }
        }
    }

    fn graph(&mut self, ui: &mut Ui, editable: bool, height: f32) {
        let l = look();
        let (r, res) = ui.allocate_exact_size(vec2(ui.available_width(), height), if editable { Sense::click_and_drag() } else { Sense::hover() });
        let plot = Rect::from_min_max(r.min + vec2(44.0, 26.0), r.max - vec2(12.0, 26.0));
        let to = |t: f32, d: f32| pos2(egui::lerp(plot.x_range(), t / 100.0), egui::lerp(plot.bottom()..=plot.top(), d / 100.0));
        let Some(c) = self.cfg.curve_mut(self.curve) else { return };
        if editable && let Some(p) = res.interact_pointer_pos() {
            // A drag is only reported once the pointer has moved, so look at where it was pressed.
            if res.drag_started() {
                let p = ui.input(|i| i.pointer.press_origin()).unwrap_or(p);
                self.drag = c.points.iter().enumerate().map(|(i, q)| (i, to(q.0 as f32, q.1 as f32).distance(p))).filter(|d| d.1 < 18.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|d| d.0);
            }
            if let Some(i) = self.drag.filter(|_| res.dragged()) {
                c.move_point(i, egui::remap(p.x, plot.x_range(), 0.0..=100.0), egui::remap(p.y, plot.bottom()..=plot.top(), 0.0..=100.0));
            }
        }
        let c = c.clone();
        if res.drag_stopped() && self.drag.take().is_some() {
            self.changed();
            if self.fan_curve().id == c.id {
                self.use_fan(c.id);
            }
        }
        let p = ui.painter();
        let small = plain(12.5);
        for v in [0.0, 25.0, 50.0, 75.0, 100.0] {
            p.line_segment([to(0.0, v), to(100.0, v)], Stroke::new(1.0, l.line));
            p.text(to(0.0, v) - vec2(12.0, 0.0), Align2::RIGHT_CENTER, format!("{v:.0}%"), small.clone(), l.sub);
            p.text(to(v, 0.0) + vec2(0.0, 16.0), Align2::CENTER_CENTER, self.temp(v), small.clone(), l.sub);
        }
        let mut pts: Vec<Pos2> = c.points.iter().map(|q| to(q.0 as f32, q.1 as f32)).collect();
        if let Some(q) = c.points.last().filter(|q| q.0 < 100) {
            pts.push(to(100.0, q.1 as f32));
        }
        // Light under the line, fading towards the bottom.
        let mut m = Mesh::default();
        for (i, q) in pts.iter().enumerate() {
            let strength = 0.04 + 0.34 * (plot.bottom() - q.y) / plot.height();
            m.colored_vertex(*q, l.glow.gamma_multiply(strength));
            m.colored_vertex(pos2(q.x, plot.bottom()), l.glow.gamma_multiply(0.02));
            if i > 0 {
                let a = i as u32 * 2;
                m.add_triangle(a - 2, a - 1, a);
                m.add_triangle(a - 1, a, a + 1);
            }
        }
        p.add(m);
        p.line(pts, Stroke::new(2.0, l.accent));
        for (i, q) in c.points.iter().enumerate().filter(|_| editable) {
            let at = to(q.0 as f32, q.1 as f32);
            if self.drag == Some(i) {
                p.circle_filled(at, 13.0, l.accent.gamma_multiply(0.25));
            }
            p.circle(at, 5.5, if l.dark { Color32::from_rgb(20, 25, 34) } else { Color32::WHITE }, Stroke::new(2.0, l.accent));
        }
        // Where the laptop is now.
        let t = self.now.cpu_temp;
        let at = to(t, c.duty_at(t));
        p.line_segment([to(t, 0.0), to(t, 100.0) - vec2(0.0, 4.0)], Stroke::new(1.0, l.ink.gamma_multiply(0.35)));
        p.text(to(t, 100.0) - vec2(0.0, 14.0), Align2::CENTER_CENTER, format!("Now {}", self.temp(t)), small, l.ink);
        p.circle_filled(at, 9.0, l.ink.gamma_multiply(0.16));
        p.circle_filled(at, 4.0, l.ink);
    }

    // --- Storage ---

    fn storage(&mut self, ui: &mut Ui, room: f32) {
        Self::heading(ui, "Storage", "", |ui| {
            let opts: Vec<(usize, &str)> = self.drives.iter().enumerate().map(|(i, d)| (i, d.label.as_str())).collect();
            if !opts.is_empty() {
                seg(ui, &opts, &mut self.drive);
            }
        });
        let Some(d) = self.drives.get(self.drive) else {
            ui.label(sub("No drives found yet."));
            return;
        };
        ui.add_space(4.0);
        let l = look();
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), (room - 58.0).clamp(400.0, 520.0)), Sense::hover());
        let left = r.with_max_x(r.left() + (r.width() - GAP) * 0.46);
        let p = ui.painter();
        l.panel(p, left);
        let note = if d.healthy { "Healthy" } else { "Needs attention" };
        big_dial(p, left.with_max_y(left.bottom() - 78.0), "Life left", note, d.life_left.unwrap_or(0) as f32 / 100.0, !d.healthy, &life(d), "");
        let written = d.smart.iter().find(|s| s.0 == "Data written").map_or("n/a", |s| &s.1);
        for (i, (v, what)) in [(d.temp.map_or("n/a".into(), |t| self.temp(t)), "Temperature"), (written.to_string(), "Written so far")].into_iter().enumerate() {
            let x = left.left() + left.width() * (0.27 + 0.46 * i as f32);
            p.text(pos2(x, left.bottom() - 58.0), Align2::CENTER_CENTER, v, digits(24.0), l.ink);
            p.text(pos2(x, left.bottom() - 33.0), Align2::CENTER_CENTER, what, plain(13.5), l.sub);
        }

        let right = r.with_min_x(left.right() + GAP);
        l.panel(p, right);
        let width = right.width() - 48.0;
        clipped(p, right.min + vec2(24.0, 31.0), Align2::LEFT_CENTER, &d.model, plain(16.0), l.ink, width);
        clipped(p, right.min + vec2(24.0, 54.0), Align2::LEFT_CENTER, &format!("Firmware {}", d.firmware), plain(13.5), l.sub, width);
        if d.smart.is_empty() {
            p.text(right.min + vec2(24.0, 92.0), Align2::LEFT_CENTER, "No health readings from this drive yet.", plain(13.5), l.sub);
        }
        // What was written so far already stands on the left.
        let facts: Vec<_> = d.smart.iter().filter(|s| s.0 != "Data written").collect();
        let step = ((right.height() - 88.0) / facts.len().max(1) as f32).min(58.0);
        for (i, (k, v)) in facts.into_iter().enumerate() {
            let y = right.top() + 76.0 + step * i as f32;
            p.line_segment([pos2(right.left() + 24.0, y), pos2(right.right() - 24.0, y)], Stroke::new(1.0, l.line));
            p.text(pos2(right.left() + 24.0, y + step / 2.0), Align2::LEFT_CENTER, k, plain(14.5), l.sub);
            p.text(pos2(right.right() - 24.0, y + step / 2.0), Align2::RIGHT_CENTER, v, plain(15.0), l.ink);
        }
    }

    // --- Keys ---

    fn keys(&mut self, ui: &mut Ui) {
        let l = look();
        let running = self.hw.keys_running();
        Self::heading(ui, "Keys", if running { "Hold Fn and press a key. If one does nothing, pick it here and teach it." } else { "The tray part isn't running, so no keys are handled. Close this window and start the app again." }, |_| {});
        let (key, icon, name, what) = KEYS.into_iter().find(|k| k.0 == self.key).unwrap_or(KEYS[0]);
        let gap = 10.0;
        let w = (ui.available_width() - gap * 6.0) / 7.0;
        let h = 122.0;
        let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), h * 2.0 + gap), Sense::hover());
        for (i, (k, icon, name, _)) in KEYS.into_iter().enumerate() {
            let r = Rect::from_min_size(all.min + vec2((w + gap) * (i % 7) as f32, (h + gap) * (i / 7) as f32), vec2(w, h));
            let res = ui.interact(r, Id::unique(("cap", k)), Sense::click());
            res.widget_info(|| WidgetInfo::selected(Role::Button, true, k == key, format!("{k}, {name}")));
            let live = keys::HANDLED.iter().any(|h| h.0 == k);
            let on = k == key;
            let p = ui.painter();
            l.panel(p, r);
            if on {
                l.picked(p, r, 18.0);
            } else if res.hovered() {
                p.rect_filled(r, 18.0, l.hover);
            }
            if res.has_focus() {
                l.focus(p, r, 18.0);
            }
            p.text(r.min + vec2(15.0, 20.0), Align2::LEFT_CENTER, k, plain(13.0), l.sub);
            self.icons.paint(p, icon, r.center() - vec2(0.0, 2.0), 26.0, if on { l.accent } else if live { l.ink } else { l.sub });
            clipped(p, r.center_bottom() - vec2(0.0, 21.0), Align2::CENTER_CENTER, name, plain(13.5), if live || on { l.ink } else { l.sub }, w - 12.0);
            if res.clicked() {
                self.key = k;
                self.stop_teaching();
                self.taught = None;
            }
        }
        ui.add_space(GAP - 6.0);

        let live = keys::HANDLED.iter().any(|h| h.0 == key);
        let teaching = self.teach.as_ref().is_some_and(|t| t.key == key);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 92.0), Sense::hover());
        let p = ui.painter();
        l.panel(p, r);
        self.icons.paint(p, icon, pos2(r.left() + 44.0, r.center().y), 30.0, l.accent);
        p.text(pos2(r.left() + 84.0, r.top() + 34.0), Align2::LEFT_CENTER, format!("{name}, Fn + {key}"), plain(17.0), l.ink);
        let (text, color) = if teaching {
            (format!("Hold Fn and press {key} now."), l.warm)
        } else if let Some(t) = &self.taught {
            (t.clone(), l.sub)
        } else if !live {
            (format!("{what}. This one works without Aileron."), l.sub)
        } else {
            (format!("{what}."), l.sub)
        };
        clipped(p, pos2(r.left() + 84.0, r.top() + 59.0), Align2::LEFT_CENTER, &text, plain(14.0), color, r.width() - 84.0 - if live { 170.0 } else { 24.0 });
        if live && running {
            let mut pressed = false;
            at_right(ui, r.shrink2(vec2(24.0, 0.0)), |ui| pressed = button(ui, if teaching { "Stop" } else { "Teach this key" }, teaching).clicked());
            if pressed {
                self.teach_key(key);
            }
        }
    }

    // --- Settings ---

    fn settings(&mut self, ui: &mut Ui) {
        Self::heading(ui, "Settings", "", |_| {});
        let mut s = self.cfg.settings.clone();
        panel(ui, 22.0, |ui| {
            setting(ui, true, "Close to tray", "Keeps the Fn keys working", |ui| _ = switch(ui, "Close to tray", &mut s.keep_in_tray));
            setting(ui, false, "Pop-outs", "At the edge of the screen when you press a function key", |ui| _ = switch(ui, "Pop-outs", &mut s.popouts));
            let was = self.autostart;
            let mut start = was.unwrap_or(false);
            setting(ui, false, "Start with Windows", "From a copy in Program Files", |ui| {
                if was.is_some() { switch(ui, "Start with Windows", &mut start); } else { ui.label(sub("Checking")); }
            });
            setting(ui, false, "Temperature in the tray", "", |ui| _ = switch(ui, "Temperature in the tray", &mut s.temp_in_tray));
            setting(ui, false, "Temperature unit", "", |ui| _ = seg(ui, &[(false, "Celsius"), (true, "Fahrenheit")], &mut s.fahrenheit));
            if was.is_some_and(|w| w != start) {
                self.autostart = Some(start);
                self.hw.set_autostart(start);
            }
        });
        ui.add_space(GAP - 6.0);
        panel(ui, 22.0, |ui| {
            setting(ui, true, "Theme", "", |ui| _ = seg(ui, &[(Shade::Dark, "Dark"), (Shade::Light, "Light")], &mut s.theme));
            setting(ui, false, "Transparency", "", |ui| {
                ui.label(txt(format!("{}%", s.transparency), 15.0));
                slider(ui, "Transparency", &mut s.transparency, 0..=100, 1, 230.0);
            });
            setting(ui, false, "Accent color", "", |ui| {
                ui.color_edit_button_srgb(&mut s.accent).on_hover_text("Custom color");
                ui.add_space(6.0);
                ui.spacing_mut().item_spacing.x = 2.0;
                for c in ACCENTS.iter().rev() {
                    let (r, res) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
                    res.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Accent color"));
                    ui.painter().circle_filled(r.center(), 10.0, Color32::from_rgb(c[0], c[1], c[2]));
                    if s.accent == *c || res.has_focus() {
                        ui.painter().circle_stroke(r.center(), 13.5, Stroke::new(1.6, look().ink));
                    }
                    if res.clicked() {
                        s.accent = *c;
                    }
                }
            });
        });
        if s != self.cfg.settings {
            self.cfg.settings = s;
            self.changed();
        }
    }
}

/// A dial with its number inside and its name in the gap below.
#[allow(clippy::too_many_arguments)]
fn big_dial(p: &Painter, slot: Rect, name: &str, note: &str, part: f32, hot: bool, number: &str, unit: &str) {
    let l = look();
    // The arc reaches 1.2 times as far as the pool, and the name needs a line and a half below it.
    let radius = ((slot.width() - 46.0) / 2.4).min((slot.height() - 96.0) / 2.25).min(132.0);
    let c = pos2(slot.center().x, slot.center().y - 14.0);
    dial(p, c, radius, part, hot);
    let size = radius * if number.len() > 4 { 0.56 } else { 0.7 };
    // Signs hang to the right, so the figure itself sits in the middle.
    let figure = number.trim_end_matches(['°', '%']);
    let sign = &number[figure.len()..];
    let at = c - vec2(if sign.is_empty() { 0.0 } else { size * 0.07 }, if unit.is_empty() { 0.0 } else { radius * 0.06 });
    let r = p.text(at, Align2::CENTER_CENTER, figure, digits(size), l.on_pool);
    if sign == "°" {
        p.text(r.right_top() + vec2(1.0, 0.0), Align2::LEFT_TOP, sign, digits(size), l.on_pool);
    } else if !sign.is_empty() {
        p.text(pos2(r.right() + 3.0, r.center().y + size * 0.34), Align2::LEFT_BOTTOM, sign, digits(size * 0.4), l.on_pool);
    }
    if !unit.is_empty() {
        p.text(c + vec2(0.0, radius * 0.4), Align2::CENTER_CENTER, unit, plain(13.0), l.sub_on_pool);
    }
    p.text(pos2(c.x, c.y + radius + 24.0), Align2::CENTER_CENTER, name, plain(17.0), l.ink);
    clipped(p, pos2(c.x, c.y + radius + 47.0), Align2::CENTER_CENTER, note, plain(13.5), l.sub, slot.width() - 24.0);
}

/// One thing a mode can set.
fn row(ui: &mut Ui, high: f32, label: &str, note: &str, on: &mut bool, control: impl FnOnce(&mut Ui)) {
    line(ui);
    ui.horizontal(|ui| {
        ui.set_height(high);
        check(ui, label, note, on);
        if *on {
            ui.with_layout(Layout::right_to_left(Align::Center), control);
        }
    });
}

/// Puts something at the right end of a space that is already taken.
fn at_right(ui: &mut Ui, r: Rect, add: impl FnOnce(&mut Ui)) {
    add(&mut ui.new_child(UiBuilder::new().max_rect(r).layout(Layout::right_to_left(Align::Center))));
}

fn setting(ui: &mut Ui, first: bool, label: &str, note: &str, control: impl FnOnce(&mut Ui)) {
    if !first {
        line(ui);
    }
    let l = look();
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
    let end = ui.painter().text(r.left_center() + vec2(2.0, 0.0), Align2::LEFT_CENTER, label, plain(15.0), l.ink).right();
    ui.painter().text(pos2(end + 12.0, r.center().y + 0.5), Align2::LEFT_CENTER, note, plain(13.5), l.sub);
    at_right(ui, r, control);
}

/// A button that opens a list of curves.
fn choose(ui: &mut Ui, options: &[(u32, String)], value: &mut u32) {
    let l = look();
    let name = options.iter().find(|c| c.0 == *value).map_or("", |c| &c.1);
    let (r, res) = ui.allocate_exact_size(vec2(200.0, 36.0), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, format!("Fans: {name}")));
    let p = ui.painter();
    p.rect_filled(r, 12.0, l.field);
    if res.hovered() {
        p.rect_filled(r, 12.0, l.hover);
    }
    if res.has_focus() {
        l.focus(p, r, 12.0);
    }
    clipped(p, r.left_center() + vec2(15.0, 0.0), Align2::LEFT_CENTER, name, plain(14.5), l.ink, 145.0);
    let c = r.right_center() - vec2(19.0, 0.0);
    p.line(vec![c + vec2(-4.0, -1.8), c + vec2(0.0, 2.2), c + vec2(4.0, -1.8)], Stroke::new(1.5, l.sub));
    Popup::menu(&res).width(200.0).gap(6.0).show(|ui| {
        ui.set_min_width(186.0);
        ui.spacing_mut().button_padding = vec2(12.0, 7.0);
        for (id, n) in options {
            if ui.selectable_label(*id == *value, n).clicked() {
                *value = *id;
            }
        }
    });
}
