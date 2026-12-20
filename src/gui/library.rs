//! Library popover: part presets (EQ, crossover, compressor / limiter, gate, delays, whole output)
//! for the page that is open. Applying changes only that section of the channel (undo works).

use super::dialogs::Action;
use super::theme::*;
use super::{App, Page, Sel};
use crate::library::{self, Item, Kind};
use crate::model::{DspState, INPUTS, OUTPUTS};
use egui::{Color32, CornerRadius, Sense, Stroke, Vec2};

/// Library popover state while it is open.
pub struct LibUi {
    pub kind: Kind,
    pub name: String,
    /// also apply to these channels (0..7)
    pub also: [bool; INPUTS + OUTPUTS],
    pub items: Vec<Item>,
}

impl App {
    /// Library kinds that fit the open page (first = default).
    pub(super) fn library_kinds(&self) -> Vec<Kind> {
        match (self.sel, self.page) {
            (Sel::Out(_), Page::Freq) => vec![Kind::Eq, Kind::Crossover, Kind::Output],
            (Sel::Out(_), Page::Dyn) => vec![Kind::Dynamics],
            (Sel::Out(_), Page::Delay) => vec![Kind::Delay],
            (Sel::Out(_), Page::Channel) => vec![Kind::Output, Kind::Eq, Kind::Crossover, Kind::Dynamics],
            (Sel::In(_), _) => vec![Kind::Gate],
            _ => vec![],
        }
    }

    pub(super) fn open_library(&mut self, anchor: egui::Rect) {
        let kinds = self.library_kinds();
        let Some(k) = kinds.first().copied() else { return };
        let keep = self.lib.as_ref().map(|l| l.kind).filter(|k| kinds.contains(k)).unwrap_or(k);
        self.lib = Some(LibUi { kind: keep, name: String::new(), also: [false; INPUTS + OUTPUTS], items: library::list(&self.engine.data_dir, Some(keep)) });
        self.popup = Some((super::Popup::Library, anchor));
    }

    pub(super) fn reload_library(&mut self) {
        if let Some(l) = self.lib.as_mut() {
            l.items = library::list(&self.engine.data_dir, Some(l.kind));
        }
    }

    pub(super) fn library_popover(&mut self, ui: &mut egui::Ui, s: &mut DspState) {
        let ch = match self.sel {
            Sel::In(i) => i,
            Sel::Out(o) => INPUTS + o,
            Sel::System => return,
        };
        let kinds = self.library_kinds();
        let Some(mut lib) = self.lib.take() else { return };
        if !kinds.contains(&lib.kind) {
            lib.kind = kinds[0];
            lib.items = library::list(&self.engine.data_dir, Some(lib.kind));
        }
        caption(ui, "Library");
        if kinds.len() > 1 {
            ui.add_space(4.0);
            let names: Vec<&str> = kinds.iter().map(|k| match k {
                Kind::Eq => "EQ",
                Kind::Crossover => "Crossover",
                Kind::Dynamics => "Dynamics",
                Kind::Output => "Whole output",
                k => k.label(),
            }).collect();
            let cur = kinds.iter().position(|k| *k == lib.kind).unwrap_or(0);
            if let Some(i) = segmented(ui, &names, cur, ui.available_width(), 26.0) {
                lib.kind = kinds[i];
                lib.items = library::list(&self.engine.data_dir, Some(lib.kind));
            }
        }
        let target = super::ch_name(ch);
        let what = match lib.kind {
            Kind::Delay => "Sets the delays of all four outputs.".to_string(),
            Kind::Output => format!("Everything {target} does to the sound (EQ, crossover, dynamics, delay, level, polarity); its name and routing stay."),
            k => format!("Only the {} of {target} changes.", k.label().to_lowercase()),
        };
        ui.add_space(4.0);
        ui.label(egui::RichText::new(what).color(TEXT3).size(11.5));
        ui.add_space(6.0);

        // the presets
        let mut apply: Option<Item> = None;
        let mut delete: Option<String> = None;
        egui::ScrollArea::vertical().max_height(250.0).show(ui, |ui| {
            for it in &lib.items {
                ui.horizontal(|ui| {
                    let w = ui.available_width();
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::click());
                    let hot = resp.hovered();
                    if hot {
                        ui.painter().rect_filled(r, CornerRadius::same(6), BG3);
                    }
                    let t = ui.painter().text(r.left_center() + Vec2::new(8.0, 0.0), egui::Align2::LEFT_CENTER, &it.name, regular(12.5), TEXT);
                    if it.builtin {
                        ui.painter().text(egui::pos2(t.right() + 8.0, r.center().y), egui::Align2::LEFT_CENTER, "built-in", regular(10.5), TEXT4);
                    }
                    // buttons on the right
                    let mut bx = r.right() - 4.0;
                    if !it.builtin {
                        let br = egui::Rect::from_min_max(egui::pos2(bx - 22.0, r.top() + 3.0), egui::pos2(bx, r.bottom() - 3.0));
                        let d = ui.interact(br, ui.id().with(("libdel", &it.name)), Sense::click());
                        ui.painter().text(br.center(), egui::Align2::CENTER_CENTER, "×", regular(15.0), if d.hovered() { DANGER } else { TEXT3 });
                        if d.on_hover_text("Delete this preset").clicked() {
                            delete = Some(it.name.clone());
                        }
                        bx = br.left() - 4.0;
                    }
                    let ar = egui::Rect::from_min_max(egui::pos2(bx - 58.0, r.top() + 3.0), egui::pos2(bx, r.bottom() - 3.0));
                    let a = ui.interact(ar, ui.id().with(("libapply", &it.name)), Sense::click());
                    ui.painter().rect(ar, CornerRadius::same(5), if a.hovered() { ACCENT } else { BG4 }, Stroke::new(1.0_f32, if a.hovered() { ACCENT } else { LINE2 }), egui::StrokeKind::Inside);
                    ui.painter().text(ar.center(), egui::Align2::CENTER_CENTER, "Apply", semibold(11.5), if a.hovered() { Color32::from_rgb(0x0e, 0x10, 0x13) } else { TEXT });
                    if a.clicked() || resp.double_clicked() {
                        apply = Some(it.clone());
                    }
                });
            }
        });

        // apply to more channels
        if lib.kind.per_channel() {
            let group: Vec<usize> = if ch < INPUTS { (0..INPUTS).collect() } else { (INPUTS..INPUTS + OUTPUTS).collect() };
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Also apply to").color(TEXT3).size(11.5));
                for c in group.into_iter().filter(|c| *c != ch) {
                    let label = if c < INPUTS { format!("In {}", (b'A' + c as u8) as char) } else { format!("Out {}", c - INPUTS + 1) };
                    let on = lib.also[c];
                    let b = egui::Button::new(egui::RichText::new(label).size(11.5).color(if on { Color32::from_rgb(0x0e, 0x10, 0x13) } else { TEXT2 }))
                        .fill(if on { ACCENT } else { BG3 })
                        .stroke(Stroke::new(1.0_f32, if on { ACCENT } else { LINE2 }))
                        .corner_radius(CornerRadius::same(11));
                    if ui.add(b).clicked() {
                        lib.also[c] = !on;
                    }
                }
            });
        }

        // save the current section
        ui.add_space(8.0);
        hairline(ui);
        ui.add_space(8.0);
        let save_label = if lib.kind == Kind::Delay { "Save the current delays as".to_string() } else { format!("Save {target}'s {} as", lib.kind.label().to_lowercase()) };
        ui.label(egui::RichText::new(save_label).color(TEXT3).size(11.5));
        let mut save = false;
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut lib.name).desired_width(ui.available_width() - 76.0).hint_text("name, e.g. Club PA limiter"));
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                save = true;
            }
            if flat_button(ui, "Save", !lib.name.trim().is_empty()).clicked() {
                save = true;
            }
        });

        if let Some(it) = apply {
            let mut chans = vec![ch];
            if lib.kind.per_channel() {
                chans.extend((0..INPUTS + OUTPUTS).filter(|c| lib.also[*c] && *c != ch && lib.kind.fits(*c)));
            }
            self.touch(format!("library-{}", it.name));
            let mut err = None;
            for c in &chans {
                if let Err(e) = library::apply(it.kind, s, *c, &it.data) {
                    err = Some(e);
                }
            }
            match err {
                Some(e) => self.toast(e),
                None => {
                    let to = if it.kind == Kind::Delay { "all outputs".to_string() } else { chans.iter().map(|c| super::ch_name(*c)).collect::<Vec<_>>().join(", ") };
                    self.toast_ok(format!("“{}” applied to {to} — undo with Ctrl+Z", it.name));
                }
            }
        }
        if save {
            let name = lib.name.trim().to_string();
            // save from this frame's values (what is on screen now)
            match library::extract(lib.kind, s, ch).and_then(|d| library::save(&self.engine.data_dir, lib.kind, &name, d)) {
                Ok(()) => {
                    self.toast_ok(format!("Saved “{name}” to the library"));
                    lib.name.clear();
                    lib.items = library::list(&self.engine.data_dir, Some(lib.kind));
                }
                Err(e) => self.toast(e),
            }
        }
        let kind = lib.kind;
        self.lib = Some(lib);
        if let Some(n) = delete {
            self.ask("Delete preset?", format!("“{n}” will be removed from the library on this computer."), "Delete", true, Action::DeleteLibrary(kind, n));
        }
    }
}
