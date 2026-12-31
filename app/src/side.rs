//! Everything around the list: toolbar, places on the left, info and AI on the right, status bar, dialogs.
use jfiles_core::tr;
use crate::app::{find_title, transfer, App, Cmd, Dialog, Layout, Right, Shown};
use crate::list;
use crate::tab::{short, View};
use eframe::egui::{self, Align, Align2, Button, Color32, Context, Frame, Key, Pos2, Rect, RichText, Sense, Stroke, Ui};
use jfiles_core::{fsx, human, ops, ops::Clash, ops::Job, recycle, rename, scan, when};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

pub fn plain(ui: &Ui) -> Frame {
    Frame::new().fill(ui.visuals().panel_fill)
}

const RED: Color32 = Color32::from_rgb(214, 69, 61);

pub fn toolbar(app: &mut App, ui: &mut Ui, cmds: &mut Vec<Cmd>) {
    egui::Panel::top("tools").frame(plain(ui).inner_margin(egui::Margin::symmetric(8, 5))).show(ui, |ui| {
        ui.horizontal(|ui| {
            if ui.button(RichText::new(tr!("Home")).strong()).on_hover_text(tr!("Back to “What would you like to do?”")).clicked() {
                (app.home, app.asking, app.hint) = (true, None, None);
            }
            ui.separator();
            let p = app.active;
            if ui.button(tr!("New folder")).clicked() {
                cmds.push(Cmd::AskNew(p, true));
            }
            if ui.add(Button::new(tr!("Find files")).selected(app.find.open)).on_hover_text("Ctrl+F").clicked() {
                app.find.open = !app.find.open;
                app.find.fresh = app.find.open;
            }
            ui.menu_button(tr!("Recent"), |ui| {
                for (label, days) in [(tr!("Today"), 0), (tr!("Last 3 days"), 2), (tr!("Last 7 days"), 6), (tr!("Last 30 days"), 29), (tr!("Last year"), 364)] {
                    if ui.button(label).clicked() {
                        let q = scan::Query { after: Some(when::days_ago(days)), ..Default::default() };
                        cmds.push(Cmd::Find(p, q, tr!("Changed: {}", label)));
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button(tr!("Choose dates…")).clicked() {
                    (app.find.open, app.find.fresh) = (true, true);
                    ui.close();
                }
            });
            ui.menu_button(tr!("Free up space"), |ui| {
                let dir = app.panes[p].tab().dir.clone();
                if ui.button(tr!("What takes the most: “{}”", short(&dir))).clicked() {
                    cmds.push(Cmd::Space(p, dir.clone()));
                    ui.close();
                }
                if let Some(root) = recycle::volume_root(&dir.join("x")).filter(|r| *r != dir) {
                    if ui.button(tr!("What takes the most: all of {}", root.display())).clicked() {
                        cmds.push(Cmd::Space(p, root));
                        ui.close();
                    }
                }
                ui.separator();
                for (label, min) in [(tr!("Find duplicates (1 MB and up)"), 1u64 << 20), (tr!("Find duplicates (any size)"), 1)] {
                    if ui.button(label).clicked() {
                        cmds.push(Cmd::Dup(p, min));
                        ui.close();
                    }
                }
                ui.separator();
                let used = app.bin.map(|(b, n)| tr!(" ({0}, {1} items)", human(b), n)).unwrap_or_default();
                if ui.button(format!("{}{used}", tr!("Open recycle bin"))).clicked() {
                    recycle::open_bin();
                    ui.close();
                }
            });
            if app.set.layout.count() > 1 {
                let q = (p + 1) % app.set.layout.count();
                if ui.button(tr!("Compare both sides")).on_hover_text(tr!("Compare the folder in this pane with the next one")).clicked() {
                    let (a, b) = (p.min(q), p.max(q));
                    cmds.push(Cmd::Compare(app.panes[a].tab().dir.clone(), app.panes[b].tab().dir.clone()));
                }
            }
            let last = app.undoable.first().cloned();
            ui.add_enabled_ui(last.is_some(), |ui| {
                ui.menu_button(tr!("Undo"), |ui| {
                    ui.set_min_width(260.0);
                    ui.weak(tr!("Click one to put it back"));
                    for (path, label, at) in &app.undoable {
                        if ui.button(format!("{}  {label}", when::show(*at))).clicked() {
                            cmds.push(Cmd::Undo(path.clone()));
                            ui.close();
                        }
                    }
                });
            });
            ui.menu_button(tr!("Split view"), |ui| {
                for (l, name) in [(Layout::One, tr!("One pane")), (Layout::Two, tr!("Side by side")), (Layout::Rows, tr!("Top and bottom")), (Layout::Four, tr!("Four panes"))] {
                    ui.horizontal(|ui| {
                        let on = app.set.layout == l;
                        if layout_button(ui, l, on) | ui.selectable_label(on, name).clicked() {
                            app.set_layout(l);
                            ui.close();
                        }
                    });
                }
            });
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let tips = if app.set.right == Right::Ai { 0 } else { app.tips() };
                let ai = if tips > 0 { tr!("AI tidy ({} tips)", tips) } else { tr!("AI tidy").into() };
                for (r, label) in [(Right::Ai, ai.as_str()), (Right::Info, tr!("Preview"))] {
                    if ui.add(Button::new(label).selected(app.set.right == r)).clicked() {
                        app.set.right = if app.set.right == r { Right::Off } else { r };
                        app.save();
                    }
                }
                let mut h = app.set.hidden;
                if ui.checkbox(&mut h, tr!("Show hidden")).on_hover_text("Ctrl+H").changed() {
                    app.toggle_hidden();
                }
            });
        });
        if app.find.open {
            finder(app, ui, cmds);
        }
    });
}

fn layout_button(ui: &mut Ui, l: Layout, on: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(egui::vec2(26.0, 22.0), Sense::click());
    let v = ui.visuals();
    if on || resp.hovered() {
        ui.painter().rect_filled(r, 4, if on { v.selection.bg_fill } else { v.widgets.hovered.bg_fill });
    }
    let c = if on { v.selection.stroke.color } else { v.text_color() };
    let b = r.shrink2(egui::vec2(6.0, 5.0));
    let s = Stroke::new(1.2, c);
    ui.painter().rect_stroke(b, 1, s, egui::StrokeKind::Middle);
    if matches!(l, Layout::Two | Layout::Four) {
        ui.painter().vline(b.center().x, b.y_range(), s);
    }
    if matches!(l, Layout::Rows | Layout::Four) {
        ui.painter().hline(b.x_range(), b.center().y, s);
    }
    let tip = match l {
        Layout::One => tr!("Single"),
        Layout::Two => tr!("Left and right"),
        Layout::Rows => tr!("Above and below"),
        Layout::Four => tr!("Four panes"),
    };
    resp.on_hover_text(tip).clicked()
}

fn finder(app: &mut App, ui: &mut Ui, cmds: &mut Vec<Cmd>) {
    let p = app.active;
    let dir = app.panes[p].tab().dir.clone();
    let f = &mut app.find;
    let mut go = false;
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(tr!("Find in “{}”", short(&dir)));
        let r = ui.add(egui::TextEdit::singleline(&mut f.q.name).hint_text(tr!("Name, e.g. quote 2026 or *.log")).desired_width(210.0));
        if std::mem::take(&mut f.fresh) {
            r.request_focus();
        }
        go |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        ui.label(tr!("Extension"));
        let r = ui.add(egui::TextEdit::singleline(&mut f.q.ext).hint_text("pdf, xlsx").desired_width(80.0));
        go |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        ui.label(tr!("Date"));
        for (s, hint) in [(&mut f.from, "2026-12-01"), (&mut f.to, "2026-12-31")] {
            let bad = !s.trim().is_empty() && when::parse_day(s, false).is_none();
            let mut e = egui::TextEdit::singleline(s).hint_text(hint).desired_width(82.0);
            if bad {
                e = e.text_color(RED);
            }
            let r = ui.add(e);
            go |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        }
        ui.label(tr!("At least"));
        egui::ComboBox::from_id_salt("min").width(74.0).selected_text(f.q.min.map(human).unwrap_or(tr!("Any").into())).show_ui(ui, |ui| {
            for v in [None, Some(1u64 << 20), Some(10 << 20), Some(100 << 20), Some(1 << 30)] {
                ui.selectable_value(&mut f.q.min, v, v.map(human).unwrap_or(tr!("Any").into()));
            }
        });
        ui.checkbox(&mut f.q.dirs, tr!("Include folders"));
        ui.checkbox(&mut f.q.deep, tr!("Include node_modules, .git"));
        go |= ui.button(tr!("Find")).clicked();
        if ui.button(tr!("Close")).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
            f.open = false;
        }
    });
    if go {
        f.q.after = when::parse_day(&f.from, false);
        f.q.before = when::parse_day(&f.to, true);
        cmds.push(Cmd::Find(p, f.q.clone(), find_title(&f.q)));
    }
}

pub fn places(app: &mut App, ui: &mut Ui, cmds: &mut Vec<Cmd>) {
    egui::Panel::left("places").default_size(178.0).size_range(120.0..=320.0).frame(plain(ui).inner_margin(egui::Margin::symmetric(6, 6))).show(ui, |ui| {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let home = jfiles_core::home();
            let mut list: Vec<(String, PathBuf)> = vec![(tr!("Home folder").into(), home.clone())];
            for (n, d) in [(tr!("Desktop"), "Desktop"), (tr!("Downloads"), "Downloads"), (tr!("Documents"), "Documents"), (tr!("Pictures"), "Pictures")] {
                list.push((n.into(), home.join(d)));
            }
            place_rows(app, ui, &list, cmds);
            if !app.set.stars.is_empty() {
                head(ui, tr!("Favorites"));
                let v: Vec<_> = app.set.stars.iter().map(|d| (short(d), d.clone())).collect();
                place_rows(app, ui, &v, cmds);
            }
            head(ui, tr!("Drives"));
            let here = app.panes[app.active].tab().dir.clone();
            for d in &app.drives {
                let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 36.0), Sense::click());
                let v = ui.visuals();
                if resp.hovered() || here == d.path {
                    ui.painter().rect_filled(r, 4, v.widgets.hovered.bg_fill.gamma_multiply(0.5));
                }
                let used = if d.total > 0 { 1.0 - d.free as f32 / d.total as f32 } else { 0.0 };
                list::text(ui, &d.label, r.min + egui::vec2(8.0, 11.0), 60.0, v.text_color(), 13.5);
                let free = if d.total > 0 { tr!("{} free", human(d.free)) } else { tr!("Offline").into() };
                ui.painter().text(Pos2::new(r.right() - 8.0, r.top() + 11.0), Align2::RIGHT_CENTER, free, egui::FontId::proportional(11.5), if used > 0.95 { RED } else { v.weak_text_color() });
                let bar = Rect::from_min_size(r.min + egui::vec2(8.0, 23.0), egui::vec2(r.width() - 16.0, 5.0));
                ui.painter().rect_filled(bar, 2, v.widgets.inactive.bg_fill);
                let c = if used > 0.95 { RED } else { Color32::from_rgb(84, 146, 230) };
                ui.painter().rect_filled(Rect::from_min_size(bar.min, egui::vec2(bar.width() * used, 5.0)), 2, c);
                if app.drag.is_some() && over(ui, r) {
                    app.drop_to = Some(d.path.clone());
                }
                if resp.clicked() {
                    cmds.push(Cmd::Go(app.active, d.path.clone()));
                }
                let path = d.path.clone();
                let p = app.active;
                resp.context_menu(|ui| {
                    if ui.button(tr!("Analyze space")).clicked() {
                        cmds.push(Cmd::Space(p, path.clone()));
                        ui.close();
                    }
                });
            }
        });
    });
}

fn head(ui: &mut Ui, s: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(s).small().weak());
}

fn over(ui: &Ui, r: Rect) -> bool {
    ui.input(|i| i.pointer.latest_pos()).is_some_and(|m| r.contains(m))
}

fn place_rows(app: &mut App, ui: &mut Ui, list: &[(String, PathBuf)], cmds: &mut Vec<Cmd>) {
    let here = app.panes[app.active].tab().dir.clone();
    for (name, d) in list {
        let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 25.0), Sense::click());
        let v = ui.visuals();
        let drop = app.drag.is_some() && over(ui, r);
        if here == *d {
            ui.painter().rect_filled(r, 4, v.selection.bg_fill);
        } else if resp.hovered() || drop {
            ui.painter().rect_filled(r, 4, v.widgets.hovered.bg_fill.gamma_multiply(0.5));
        }
        let c = if here == *d { v.selection.stroke.color } else { v.text_color() };
        list::text(ui, name, r.left_center() + egui::vec2(8.0, 0.0), r.width() - 12.0, c, 13.5);
        if drop {
            app.drop_to = Some(d.clone());
        }
        if resp.clicked() {
            cmds.push(Cmd::Go(app.active, d.clone()));
        }
        if resp.middle_clicked() {
            cmds.push(Cmd::GoNew(app.active, d.clone()));
        }
        let resp = resp.on_hover_text(d.to_string_lossy());
        if app.set.stars.contains(d) {
            resp.context_menu(|ui| {
                if ui.button(tr!("Remove from favorites")).clicked() {
                    cmds.push(Cmd::Star(d.clone()));
                    ui.close();
                }
            });
        }
    }
}

pub fn tabs(app: &mut App, ui: &mut Ui, p: usize, cmds: &mut Vec<Cmd>) {
    let cur = app.panes[p].cur;
    let n = app.panes[p].tabs.len();
    let full = ui.available_width();
    let (bar, _) = ui.allocate_exact_size(egui::vec2(full, 26.0), Sense::hover());
    let w = ((full - 30.0) / n as f32).min(180.0);
    for i in 0..n {
        let title = app.panes[p].tabs[i].title();
        let r = Rect::from_min_size(bar.min + egui::vec2(i as f32 * w, 0.0), egui::vec2(w - 1.0, 26.0));
        let resp = ui.interact(r, ui.scope_id().with(("tab", p, i)), Sense::click());
        let v = ui.visuals();
        let on = i == cur;
        if !on {
            ui.painter().rect_filled(r, 0, if resp.hovered() { v.widgets.hovered.bg_fill.gamma_multiply(0.5) } else { v.panel_fill });
        }
        let c = if on { v.strong_text_color() } else { v.weak_text_color() };
        list::text(ui, &title, r.left_center() + egui::vec2(10.0, 0.0), w - 32.0, c, 13.0);
        let closable = n > 1 || !matches!(app.panes[p].tabs[i].view, View::Folder);
        if closable && (on || resp.contains_pointer()) {
            let x = Rect::from_center_size(Pos2::new(r.right() - 12.0, r.center().y), egui::vec2(16.0, 16.0));
            let xr = ui.interact(x, ui.scope_id().with(("x", p, i)), Sense::click());
            let xc = if xr.hovered() { v_strong(ui) } else { ui.visuals().weak_text_color() };
            let q = x.shrink(5.0);
            ui.painter().line_segment([q.left_top(), q.right_bottom()], Stroke::new(1.3, xc));
            ui.painter().line_segment([q.right_top(), q.left_bottom()], Stroke::new(1.3, xc));
            if xr.clicked() {
                cmds.push(Cmd::CloseTab(p, i));
                continue;
            }
        }
        if resp.clicked() {
            cmds.push(Cmd::PickTab(p, i));
        }
        if resp.middle_clicked() {
            cmds.push(Cmd::CloseTab(p, i));
        }
        if app.drag.is_some() && !on && over(ui, r) && matches!(app.panes[p].tabs[i].view, View::Folder) {
            app.drop_to = Some(app.panes[p].tabs[i].dir.clone());
        }
    }
    let plus = Rect::from_min_size(bar.min + egui::vec2(n as f32 * w + 4.0, 3.0), egui::vec2(20.0, 20.0));
    if ui.put(plus, Button::new("+").frame(false)).on_hover_text(tr!("New tab Ctrl+T")).clicked() {
        let d = app.panes[p].tabs[cur].dir.clone();
        cmds.push(Cmd::GoNew(p, d));
    }
}

fn v_strong(ui: &Ui) -> Color32 {
    ui.visuals().strong_text_color()
}

pub fn pathbar(app: &mut App, ui: &mut Ui, p: usize, cmds: &mut Vec<Cmd>) {
    let hidden = app.set.hidden;
    let full = ui.available_width();
    ui.allocate_ui_with_layout(egui::vec2(full, 28.0), egui::Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_height(28.0);
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.x = 1.0;
        ui.spacing_mut().button_padding = egui::vec2(4.0, 2.0);
        let t = &app.panes[p].tabs[app.panes[p].cur];
        let folder = matches!(t.view, View::Folder);
        let (dir, can_back, can_ahead) = (t.dir.clone(), !t.back.is_empty() || !folder, !t.ahead.is_empty());
        if ui.add_enabled(can_back, Button::new("←").frame(false)).on_hover_text(tr!("Back Alt+←")).clicked() {
            cmds.push(Cmd::Back(p));
        }
        if ui.add_enabled(can_ahead, Button::new("→").frame(false)).on_hover_text(tr!("Forward Alt+→")).clicked() {
            cmds.push(Cmd::Ahead(p));
        }
        if ui.add_enabled(dir.parent().is_some(), Button::new("↑").frame(false)).on_hover_text(tr!("Up Backspace")).clicked() {
            cmds.push(Cmd::Up(p));
        }
        let filter_w = 110.0f32.min(full * 0.28);
        let room = (ui.available_width() - filter_w - 14.0).max(40.0);
        let (r, resp) = ui.allocate_exact_size(egui::vec2(room, 24.0), Sense::click());
        if let Some((_, s, fresh)) = app.path_edit.as_mut().filter(|e| e.0 == p) {
            let e = ui.put(r, egui::TextEdit::singleline(s).desired_width(room));
            if std::mem::take(fresh) {
                e.request_focus();
            }
            let enter = ui.input(|i| i.key_pressed(Key::Enter));
            if e.lost_focus() {
                let want = PathBuf::from(s.trim().trim_matches('"'));
                app.path_edit = None;
                if enter && !want.as_os_str().is_empty() {
                    cmds.push(Cmd::Go(p, want));
                }
            }
        } else {
            crumbs(ui, r, &dir, p, app.drag.is_some(), &mut app.drop_to, cmds);
            if resp.on_hover_cursor(egui::CursorIcon::Text).on_hover_text(tr!("Click to paste a path Ctrl+L")).clicked() {
                app.path_edit = Some((p, dir.to_string_lossy().into_owned(), true));
            }
        }
        ui.add_space(4.0);
        let t = app.panes[p].tab();
        if t.is_list() {
            let e = ui.add(egui::TextEdit::singleline(&mut t.filter).id_salt(("filter", p)).hint_text(tr!("Filter")).desired_width(filter_w));
            if e.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                t.filter.clear();
                e.surrender_focus();
            }
            if e.changed() || (e.lost_focus() && t.filter.is_empty()) {
                t.sel.clear();
                (t.cursor, t.anchor, t.reveal) = (0, 0, true);
                t.arrange(hidden);
            }
        }
    });
}

/// When it does not fit, shorten from the left so the nearest levels stay visible.
fn crumbs(ui: &mut Ui, r: Rect, dir: &Path, p: usize, dragging: bool, drop: &mut Option<PathBuf>, cmds: &mut Vec<Cmd>) {
    let font = egui::FontId::proportional(13.0);
    let color = ui.visuals().text_color();
    let mut parts: Vec<(PathBuf, std::sync::Arc<egui::Galley>)> = dir.ancestors().filter(|a| !a.as_os_str().is_empty()).map(|a| (a.to_path_buf(), ui.painter().layout_no_wrap(short(a).trim_end_matches('\\').to_string(), font.clone(), color))).collect();
    let mut used = 0.0;
    let keep = parts.iter().take_while(|x| {
        used += x.1.size().x + 16.0;
        used < r.width() - 14.0
    }).count().max(1);
    let cut = keep < parts.len();
    parts.truncate(keep);
    parts.reverse();
    let mut x = r.left() + 4.0;
    let weak = ui.visuals().weak_text_color();
    if cut {
        ui.painter().text(Pos2::new(x, r.center().y), Align2::LEFT_CENTER, "…", font.clone(), weak);
        x += 14.0;
    }
    let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(r));
    ui.set_clip_rect(r.intersect(ui.clip_rect()));
    let n = parts.len();
    for (i, (path, g)) in parts.into_iter().enumerate() {
        let b = Rect::from_min_size(Pos2::new(x, r.top() + 2.0), egui::vec2(g.size().x + 6.0, r.height() - 4.0));
        let resp = ui.interact(b, ui.scope_id().with(("crumb", p, i)), Sense::click());
        let hot = dragging && over(ui, b);
        if resp.hovered() || hot {
            ui.painter().rect_filled(b, 3, ui.visuals().widgets.hovered.bg_fill);
        }
        if hot {
            *drop = Some(path.clone());
        }
        ui.painter().galley(Pos2::new(x + 3.0, r.center().y - g.size().y / 2.0), g, color);
        x = b.right();
        if i + 1 < n {
            ui.painter().text(Pos2::new(x + 5.0, r.center().y), Align2::CENTER_CENTER, "›", font.clone(), weak);
            x += 10.0;
        }
        if resp.clicked() {
            cmds.push(Cmd::Go(p, path));
        }
    }
}

pub fn status(app: &mut App, ui: &mut Ui, cmds: &mut Vec<Cmd>) {
    egui::Panel::bottom("status").frame(plain(ui).inner_margin(egui::Margin::symmetric(10, 4))).show(ui, |ui| {
        for j in &app.jobs {
            // Do not flash a progress bar for things that finish at once
            if j.since.elapsed() < Duration::from_millis(350) {
                continue;
            }
            ui.horizontal(|ui| {
                let (f, ft, b, bt) = (j.pr.files.load(Relaxed), j.pr.files_total.load(Relaxed), j.pr.bytes.load(Relaxed), j.pr.bytes_total.load(Relaxed));
                let part = if bt > 0 { b as f32 / bt as f32 } else if ft > 0 { f as f32 / ft as f32 } else { 0.0 };
                ui.label(&j.label);
                ui.add(egui::ProgressBar::new(part).desired_width(180.0).show_percentage());
                if bt > 0 {
                    let speed = b as f64 / j.since.elapsed().as_secs_f64().max(0.1);
                    let left = (bt.saturating_sub(b)) as f64 / speed.max(1.0);
                    ui.weak(tr!("{0} / {1}, {2} per second, about {3} left", human(b), human(bt), human(speed as u64), span(left)));
                }
                if ui.button(tr!("Stop")).clicked() {
                    j.pr.stop();
                }
                let now = j.pr.now.lock().map(|n| n.clone()).unwrap_or_default();
                ui.add(egui::Label::new(RichText::new(now).small().weak()).truncate());
            });
        }
        let p = app.active;
        ui.horizontal(|ui| {
            let t = app.panes[p].tab();
            if t.is_list() {
                let n = t.rows.len();
                if t.sel.is_empty() {
                    let more = if app.set.hidden || !matches!(t.view, View::Folder) { 0 } else { t.all.iter().filter(|e| e.hidden).count() };
                    ui.label(if more > 0 { tr!("{0} items ({1} more hidden)", n, more) } else { tr!("{} items", n) });
                } else {
                    let v = t.selected();
                    let size: u64 = v.iter().map(|e| if e.is_dir { app.sizes.get(&e.path).copied().unwrap_or(0) } else { e.size }).sum();
                    ui.label(tr!("{0} items, {1} selected, {2}", n, v.len(), human(size)));
                }
            }
            let t = app.panes[p].tab();
            if t.loading {
                if let Some(w) = &t.work {
                    ui.spinner();
                    let (f, b, bt) = (w.files.load(Relaxed), w.bytes.load(Relaxed), w.bytes_total.load(Relaxed));
                    ui.label(if bt > 0 { tr!("Comparing contents {0} / {1}", human(b), human(bt)) } else { tr!("{} files checked", f) });
                    if ui.button(tr!("Stop")).clicked() {
                        w.stop();
                    }
                }
            }
            if !t.rows.is_empty() {
                if let Some(e) = &t.error {
                    ui.colored_label(RED, e);
                }
            }
            if let Some((s, at)) = &app.say {
                if at.elapsed() < Duration::from_secs(6) {
                    ui.separator();
                    ui.add(egui::Label::new(s).truncate());
                } else {
                    app.say = None;
                }
            }
            let _ = &cmds;
        });
    });
}

fn span(s: f64) -> String {
    let s = s as u64;
    if s < 60 { tr!("{} s", s) } else if s < 3600 { tr!("{} min", s / 60 + 1) } else { tr!("{0} h {1} min", s / 3600, s % 3600 / 60) }
}

pub fn right(app: &mut App, ui: &mut Ui, cmds: &mut Vec<Cmd>) {
    if app.set.right == Right::Off {
        return;
    }
    let (id, w) = if app.set.right == Right::Ai { ("ai", 350.0) } else { ("right", 290.0) };
    egui::Panel::right(id).default_size(w).size_range(220.0..=640.0).frame(plain(ui).inner_margin(10)).show(ui, |ui| {
        ui.set_min_width(ui.available_width()); // Keep the width when the content gets smaller
        match app.set.right {
            Right::Info => info(app, ui),
            _ => crate::assist::show(app, ui, cmds),
        }
    });
}

fn info(app: &mut App, ui: &mut Ui) {
    let t = app.panes[app.active].tab();
    let v = t.selected();
    if v.len() != 1 || !t.is_list() {
        ui.weak(if v.len() > 1 { tr!("{} selected", v.len()) } else { tr!("Select a file to see it here").into() });
        return;
    }
    let e = &v[0];
    ui.add(egui::Label::new(RichText::new(&e.name).strong().size(15.0)).wrap().selectable(true));
    let size = if e.is_dir { app.sizes.get(&e.path).map(|n| human(*n)).unwrap_or(tr!("Right-click to calculate").into()) } else { tr!("{0} ({1} bytes)", human(e.size), e.size) };
    egui::Grid::new("meta").num_columns(2).spacing([10.0, 3.0]).show(ui, |ui| {
        for (k, val) in [(tr!("Kind"), list::kind(e)), (tr!("Size"), size), (tr!("Modified"), when::show(e.modified)), (tr!("Created"), when::show(e.created))] {
            ui.weak(k);
            ui.label(val);
            ui.end_row();
        }
    });
    ui.add_space(6.0);
    match app.preview.as_ref().and_then(|p| p.1.as_ref()) {
        Some(Shown::Picture(tex, wh)) => {
            ui.weak(format!("{} × {}", wh[0], wh[1]));
            let s = tex.resolution_vec2();
            let k = (ui.available_width() / s.x).min(ui.available_height() / s.y).min(1.0);
            ui.image((tex.id(), s * k));
        }
        Some(Shown::Text(s, cut)) => {
            egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(s).monospace()).extend().selectable(true));
                if *cut {
                    ui.weak(tr!("(first 64 KB only)"));
                }
            });
        }
        Some(Shown::Nothing(s)) => {
            ui.add(egui::Label::new(RichText::new(s).weak()).wrap());
        }
        None => {}
    }
}

pub fn floating(ctx: &Context, pos: Pos2, s: &str) {
    egui::Area::new(egui::Id::unique("dragging")).order(egui::Order::Tooltip).fixed_pos(pos + egui::vec2(14.0, 10.0)).interactable(false).show(ctx, |ui| {
        Frame::popup(ui.style()).show(ui, |ui| ui.add(egui::Label::new(s).extend()));
    });
}

pub fn dialog(app: &mut App, ctx: &Context, cmds: &mut Vec<Cmd>) {
    let Some(mut d) = app.dialog.take() else { return };
    let mut open = true;
    let enter = ctx.input(|i| i.key_pressed(Key::Enter));
    let out = egui::Modal::new(egui::Id::unique("dialog")).show(ctx, |ui| {
        ui.set_width(if matches!(d, Dialog::Batch { .. } | Dialog::Report(_)) { 620.0 } else { 440.0 });
        match &mut d {
            Dialog::Delete(v) => {
                ui.heading(tr!("Move these {} items to the recycle bin?", v.len()));
                paths(ui, v);
                let net = v.iter().any(|p| fsx::is_network(p));
                ui.add(egui::Label::new(RichText::new(if net {
                    tr!("Network drives have no recycle bin. The files go to “{}” on the same drive and can be put back.", recycle::SHELF)
                } else {
                    tr!("This can be undone. Space is freed only after the recycle bin is emptied.").into()
                }).weak()).wrap());
                if buttons(ui, tr!("Move to recycle bin"), true, &mut open) || enter {
                    cmds.push(Cmd::Run(Job::Recycle(v.clone())));
                    open = false;
                }
            }
            Dialog::Clash { from, to, moving, count } => {
                ui.heading(tr!("“{0}” already has {1} with the same name", short(to), count));
                paths(ui, from);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    for (label, c, tip) in [(tr!("Skip those"), Clash::Skip, tr!("Only handle the ones without a clash")), (tr!("Keep both"), Clash::Both, tr!("The new one gets (2)")), (tr!("Replace old ones"), Clash::Replace, tr!("The old one goes to the recycle bin and can be put back"))] {
                        if ui.button(label).on_hover_text(tip).clicked() {
                            cmds.push(Cmd::Run(transfer(from.clone(), to.clone(), *moving, c)));
                            open = false;
                        }
                    }
                    if ui.button(tr!("Cancel")).clicked() {
                        open = false;
                    }
                });
            }
            Dialog::Rename { path, text, fresh } => {
                ui.heading(tr!("Rename"));
                let bad = name_box(ui, text, fresh);
                if (buttons(ui, tr!("Rename"), !bad, &mut open) || enter) && !bad {
                    cmds.push(Cmd::Run(Job::Rename(vec![(path.clone(), text.clone())])));
                    open = false;
                }
            }
            Dialog::New { dir, text, folder, fresh } => {
                ui.heading(if *folder { tr!("New folder") } else { tr!("New file") });
                let bad = name_box(ui, text, fresh);
                if (buttons(ui, tr!("Created"), !bad, &mut open) || enter) && !bad {
                    let p = dir.join(&*text);
                    cmds.push(Cmd::Run(if *folder { Job::NewDir(p) } else { Job::NewFile(p) }));
                    open = false;
                }
            }
            Dialog::Batch { items, spec } => batch(ui, items, spec, cmds, &mut open),
            Dialog::Report(r) => {
                ui.heading(tr!("{0}: {1} failed", r.label, r.errors.len()));
                report(ui, r);
                if ui.button(tr!("Got it")).clicked() || enter {
                    open = false;
                }
            }
        }
    });
    if open && !out.should_close() {
        app.dialog = Some(d);
    }
}

fn paths(ui: &mut Ui, v: &[PathBuf]) {
    // The file name must be visible; the folder comes after it and is cut first
    egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
        for p in v.iter().take(200) {
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new(short(p)).strong()).truncate());
                if let Some(d) = p.parent() {
                    ui.add(egui::Label::new(RichText::new(d.to_string_lossy()).small().weak()).truncate()).on_hover_text(p.to_string_lossy());
                }
            });
        }
        if v.len() > 200 {
            ui.weak(tr!("and {} more", v.len() - 200));
        }
    });
}

fn report(ui: &mut Ui, r: &ops::Report) {
    ui.label(tr!("{0} done, {1} skipped", r.done, r.skipped));
    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
        for e in r.errors.iter().take(500) {
            ui.add(egui::Label::new(RichText::new(e).size(12.5)).wrap().selectable(true));
        }
    });
}

fn buttons(ui: &mut Ui, yes: &str, ok: bool, open: &mut bool) -> bool {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let y = ui.add_enabled(ok, Button::new(RichText::new(yes).strong())).clicked();
        if ui.button(tr!("Cancel")).clicked() {
            *open = false;
        }
        y
    }).inner
}

/// Select the name without its extension. Returns whether the name cannot be used.
fn name_box(ui: &mut Ui, text: &mut String, fresh: &mut bool) -> bool {
    let mut e = egui::TextEdit::singleline(text).desired_width(f32::INFINITY).show(ui);
    if std::mem::take(fresh) {
        e.response.request_focus();
        let end = text.rfind('.').filter(|i| *i > 0).map(|i| text[..i].chars().count()).unwrap_or(text.chars().count());
        let range = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(end));
        e.state.cursor.set_char_range(Some(range));
        e.state.store(ui.ctx(), e.response.id);
    }
    match fsx::check_name(text) {
        Err(m) if !text.is_empty() => {
            ui.colored_label(RED, m);
            true
        }
        r => r.is_err(),
    }
}

fn batch(ui: &mut Ui, items: &[fsx::Entry], s: &mut rename::Spec, cmds: &mut Vec<Cmd>, open: &mut bool) {
    ui.heading(tr!("Batch rename {} items", items.len()));
    egui::Grid::new("batch").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label(tr!("Replace"));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut s.find).desired_width(170.0));
            ui.label(tr!("with"));
            ui.add(egui::TextEdit::singleline(&mut s.with).desired_width(170.0));
        });
        ui.end_row();
        ui.label(tr!("Pattern"));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut s.template).hint_text(tr!("e.g. {date}_{name}_{n}")).desired_width(230.0));
            ui.label(tr!("Start at"));
            ui.add(egui::DragValue::new(&mut s.start));
            ui.label(tr!("Digits"));
            ui.add(egui::DragValue::new(&mut s.digits).range(1..=6));
        });
        ui.end_row();
    });
    ui.weak(tr!("{name} old name   {n} number   {date} date modified   {ext} extension"));
    ui.separator();
    // With many files only the first ones are previewed, but the clash check covers all of them
    let new = rename::preview(items, s);
    let bad = new.iter().filter(|n| n.problem.is_some()).count();
    let changed = items.iter().zip(&new).filter(|(e, n)| e.name != n.name).count();
    egui::ScrollArea::vertical().max_height(260.0).auto_shrink(false).show_rows(ui, 18.0, items.len(), |ui, range| {
        for i in range {
            ui.horizontal(|ui| {
                let w = 290.0;
                let (r, _) = ui.allocate_exact_size(egui::vec2(w, 18.0), Sense::hover());
                list::text(ui, &items[i].name, r.left_center(), w - 10.0, ui.visuals().weak_text_color(), 12.5);
                let (r, _) = ui.allocate_exact_size(egui::vec2(w, 18.0), Sense::hover());
                let (s, c) = match &new[i].problem {
                    Some(p) => (tr!("{0} ({1})", new[i].name, p), RED),
                    None => (new[i].name.clone(), ui.visuals().text_color()),
                };
                list::text(ui, &s, r.left_center(), w - 4.0, c, 12.5);
            });
        }
    });
    if bad > 0 {
        ui.colored_label(RED, tr!("{} names have a problem. Fix them first.", bad));
    }
    if buttons(ui, &tr!("Rename {} items", changed), bad == 0 && changed > 0, open) {
        cmds.push(Cmd::Run(Job::Rename(items.iter().zip(new).filter(|(e, n)| e.name != n.name).map(|(e, n)| (e.path.clone(), n.name)).collect())));
        *open = false;
    }
}
