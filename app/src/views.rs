//! Views for disk space, duplicates and folder comparison.
use jfiles_core::tr;
use crate::app::{transfer, Cmd};
use crate::list::{folder, item, text};
use crate::tab::{short, CompareView, Mode, Row, Tab, View};
use eframe::egui::{self, Align2, Button, Color32, FontId, Pos2, Rect, RichText, Sense, Ui};
use jfiles_core::{compare::State, human, ops::Clash, text::Mark, when};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;

const BLUE: Color32 = Color32::from_rgb(84, 146, 230);

fn bar(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 5)).show(ui, |ui| ui.horizontal_wrapped(add));
}

fn waiting(ui: &mut Ui, s: &str) {
    let r = ui.available_rect_before_wrap();
    ui.painter().text(r.center_top() + egui::vec2(0.0, 60.0), Align2::CENTER_CENTER, s, FontId::proportional(14.0), ui.visuals().weak_text_color());
}

fn tick(ui: &mut Ui, r: Rect, on: bool, id: egui::Id) -> bool {
    let b = Rect::from_center_size(Pos2::new(r.left() + 16.0, r.center().y), egui::vec2(14.0, 14.0));
    let resp = ui.interact(b.expand(5.0), id, Sense::click());
    let v = ui.visuals();
    ui.painter().rect(b, 3, if on { BLUE } else { v.extreme_bg_color }, egui::Stroke::new(1.0, if on { BLUE } else { v.weak_text_color() }), egui::StrokeKind::Inside);
    if on {
        let s = egui::Stroke::new(1.8, Color32::WHITE);
        ui.painter().line_segment([b.min + egui::vec2(3.0, 7.0), b.min + egui::vec2(6.0, 10.0)], s);
        ui.painter().line_segment([b.min + egui::vec2(6.0, 10.0), b.min + egui::vec2(11.0, 4.0)], s);
    }
    resp.clicked()
}

/// A tree like TreeSize: largest first, folders and files mixed, each row with its share and a bar.
pub fn space(ui: &mut Ui, t: &mut Tab, p: usize, cmds: &mut Vec<Cmd>) {
    let work = t.work.clone();
    let View::Space(v) = &mut t.view else { return };
    let v = &mut **v;
    if v.space.is_none() {
        let n = work.map(|w| (w.files.load(Relaxed), w.bytes.load(Relaxed))).unwrap_or_default();
        waiting(ui, &tr!("Scanning: {0} items so far, {1}. You can do other things meanwhile.", n.0, human(n.1)));
        return;
    }
    v.arrange();
    let Some(s) = &v.space else { return };
    let junk_total: u64 = s.junk.iter().map(|j| s.dirs[j.0 as usize].size).sum();
    let mut mode = v.mode;
    let mut widest = false;
    let mut fold = false;
    bar(ui, |ui| {
        ui.selectable_value(&mut mode, Mode::Tree, tr!("Biggest first {}", human(s.dirs[0].size)));
        ui.selectable_value(&mut mode, Mode::Kinds, tr!("By file type"));
        ui.selectable_value(&mut mode, Mode::Junk, tr!("Can be regenerated {}", human(junk_total))).on_hover_text(tr!("node_modules, build output and download caches. They come back when needed."));
        if ui.button(tr!("Largest files")).clicked() {
            cmds.push(Cmd::ShowRows(p, tr!("Large: {}", short(&s.root)), s.big.clone()));
        }
        if v.mode == Mode::Tree {
            widest = ui.button(tr!("Jump to the biggest")).on_hover_text(tr!("Keep opening the largest folder, starting from the top")).clicked();
            fold = ui.button(tr!("Collapse all")).clicked();
        }
        if s.denied > 0 {
            ui.weak(tr!("{} folders could not be read and are not counted", s.denied));
        }
    });
    if !v.picked.is_empty() {
        // When the parent is ticked, do not count what is inside again
        let top: Vec<(&PathBuf, &u64)> = v.picked.iter().filter(|(k, _)| !covered(&v.picked, k)).collect();
        bar(ui, |ui| {
            let sum: u64 = top.iter().map(|x| x.1).sum();
            if ui.button(RichText::new(tr!("Move {0} ticked items ({1}) to the recycle bin…", top.len(), human(sum))).strong()).clicked() {
                cmds.push(Cmd::AskDelete(top.iter().map(|x| x.0.clone()).collect()));
            }
        });
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            v.picked.clear();
        }
    }
    let full = ui.available_width();
    // When narrow, drop the file count first, then shorten the bar
    let count_w = if full > 560.0 { 84.0 } else { 0.0 };
    let bar_w = if full > 680.0 { 150.0 } else if full > 480.0 { 96.0 } else { 56.0 };
    let right = bar_w + 50.0 + 82.0 + count_w;
    let weak = ui.visuals().weak_text_color();
    let (h, _) = ui.allocate_exact_size(egui::vec2(full, 20.0), Sense::hover());
    let x_bar = h.right() - right;
    text(ui, if v.mode == Mode::Kinds { tr!("Type") } else { tr!("Name") }, Pos2::new(h.left() + 32.0, h.center().y), 80.0, weak, 12.0);
    text(ui, tr!("Share"), Pos2::new(x_bar, h.center().y), 80.0, weak, 12.0);
    ui.painter().text(Pos2::new(x_bar + bar_w + 126.0, h.center().y), Align2::RIGHT_CENTER, tr!("Size"), FontId::proportional(12.0), weak);
    if count_w > 0.0 {
        ui.painter().text(Pos2::new(h.right() - 10.0, h.center().y), Align2::RIGHT_CENTER, tr!("Files"), FontId::proportional(12.0), weak);
    }
    let total = s.dirs[0].size.max(1);
    let n = match v.mode {
        Mode::Tree => v.rows.len(),
        Mode::Junk => s.junk.len(),
        Mode::Kinds => s.kinds.len(),
    };
    let (mut flip, mut tickd) = (None, None);
    egui::ScrollArea::vertical().id_salt(("space", t.id, v.mode as u8)).auto_shrink(false).show_rows(ui, 24.0, n, |ui, range| {
        for k in range {
            let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::click());
            let ink = ui.visuals().text_color();
            if resp.hovered() {
                ui.painter().rect_filled(r, 0, ui.visuals().widgets.hovered.bg_fill.gamma_multiply(0.35));
            }
            let y = r.center().y;
            let meter = |ui: &Ui, size: u64, whole: u64, files: Option<u64>| {
                let part = size as f32 / whole.max(1) as f32;
                let track = Rect::from_min_size(Pos2::new(x_bar, y - 6.0), egui::vec2(bar_w, 12.0));
                ui.painter().rect_filled(track, 2, ui.visuals().widgets.inactive.bg_fill.gamma_multiply(0.6));
                if size > 0 {
                    ui.painter().rect_filled(Rect::from_min_size(track.min, egui::vec2((bar_w * part.min(1.0)).max(1.0), 12.0)), 2, BLUE);
                }
                let right = |x: f32, s: String, c| ui.painter().text(Pos2::new(x, y), Align2::RIGHT_CENTER, s, FontId::proportional(12.5), c);
                right(x_bar + bar_w + 46.0, percent(part), weak);
                right(x_bar + bar_w + 126.0, human(size), ink);
                if let (true, Some(n)) = (count_w > 0.0, files) {
                    right(r.right() - 10.0, commas(n), weak);
                }
            };
            if v.mode == Mode::Kinds {
                let (ext, size, files) = &s.kinds[k];
                meter(ui, *size, total, Some(*files));
                let name = if ext.is_empty() { tr!("No extension").to_string() } else { format!(".{ext}") };
                text(ui, &name, Pos2::new(r.left() + 32.0, y), x_bar - r.left() - 40.0, ink, 13.5);
                if !ext.is_empty() && resp.on_hover_text(tr!("Click to list files of this type")).clicked() {
                    cmds.push(Cmd::FindKind(p, ext.to_string()));
                }
                continue;
            }
            let (path, name, size, whole, files, depth, dir) = match v.mode {
                Mode::Junk => {
                    let (id, rule) = &s.junk[k];
                    let d = &s.dirs[*id as usize];
                    let path = s.path(*id);
                    let rel = path.strip_prefix(&s.root).unwrap_or(&path).to_string_lossy().into_owned();
                    (path, tr!("{0}  {1} ({2})", rel, jfiles_core::lang::t(rule.what), jfiles_core::lang::t(rule.back)), d.size, junk_total, Some(d.files), 0, Some(*id))
                }
                _ => match v.rows[k] {
                    Row::Dir { id, depth } => {
                        let d = &s.dirs[id as usize];
                        let whole = if id == 0 { d.size } else { s.dirs[d.parent as usize].size };
                        let name = if id == 0 { short(&s.root) } else { d.name.to_string() };
                        (s.path(id), name, d.size, whole, Some(d.files), depth, Some(id))
                    }
                    Row::File { dir, at, depth } => {
                        let e = &v.files[&dir][at as usize];
                        (e.path.clone(), e.name.clone(), e.size, s.dirs[dir as usize].size, None, depth, None)
                    }
                },
            };
            meter(ui, size, whole, files);
            let under = covered(&v.picked, &path);
            let on = under || v.picked.contains_key(&path);
            // The top row is the analyzed folder itself and cannot be ticked
            if dir != Some(0) && tick(ui, r, on, ui.scope_id().with(("t", k))) && !under {
                tickd = Some((path.clone(), size));
            }
            let x = r.left() + 32.0 + (depth as f32 * 16.0).min((x_bar - r.left()) * 0.5);
            if let (Mode::Tree, Some(id)) = (v.mode, dir) {
                if files != Some(0) || s.kids.contains_key(&id) {
                    let (c, q) = (Pos2::new(x + 6.0, y), 4.0);
                    let tri = if v.open.contains(&id) {
                        vec![c + egui::vec2(-q, -2.0), c + egui::vec2(q, -2.0), c + egui::vec2(0.0, 3.0)]
                    } else {
                        vec![c + egui::vec2(-2.0, -q), c + egui::vec2(3.0, 0.0), c + egui::vec2(-2.0, q)]
                    };
                    ui.painter().add(egui::Shape::convex_polygon(tri, weak, egui::Stroke::NONE));
                }
                folder(ui.painter(), Pos2::new(x + 14.0, y - 8.0), 1.0);
            } else if let (Mode::Tree, Row::File { dir, at, .. }) = (v.mode, v.rows[k.min(v.rows.len() - 1)]) {
                crate::list::icon(ui, &v.files[&dir][at as usize], Pos2::new(x + 14.0, y - 8.0));
            }
            let x = if v.mode == Mode::Tree { x + 36.0 } else { x };
            text(ui, &name, Pos2::new(x, y), x_bar - x - 10.0, ink, 13.5);
            if resp.double_clicked() && dir.is_none() {
                cmds.push(Cmd::GoNew(p, path.parent().unwrap_or(&path).into()));
            } else if resp.clicked() {
                match (v.mode, dir) {
                    (Mode::Tree, Some(id)) => flip = Some(id),
                    (Mode::Junk, _) => cmds.push(Cmd::GoNew(p, path.clone())),
                    _ => {}
                }
            }
            let resp = resp.on_hover_text(tr!("{0}\n{1} of everything", path.display(), percent(size as f32 / total as f32)));
            resp.context_menu(|ui| {
                if item(ui, if dir.is_some() { tr!("Open in new tab") } else { tr!("Go to its folder") }, "") {
                    cmds.push(Cmd::GoNew(p, if dir.is_some() { path.clone() } else { path.parent().unwrap_or(&path).into() }));
                }
                if item(ui, tr!("Show in system file manager"), "") {
                    crate::os::reveal(&path);
                }
                if item(ui, tr!("Copy path"), "") {
                    crate::os::set_clip_text(path.to_string_lossy().into_owned());
                }
                if dir != Some(0) && item(ui, tr!("Move to recycle bin…"), "") {
                    cmds.push(Cmd::AskDelete(vec![path.clone()]));
                }
            });
        }
    });
    if let Some((path, size)) = tickd {
        if v.picked.remove(&path).is_none() {
            v.picked.insert(path, size);
        }
    }
    if fold {
        v.open = [0].into();
        v.stale = true;
    }
    let mut opened = Vec::new();
    if let Some(id) = flip {
        if !v.open.remove(&id) {
            opened.push(id);
        }
        v.stale = true;
    }
    if widest {
        let mut at = 0;
        // If the largest is under a fifth of its parent, it is not "mostly this" any more
        while let Some(&k) = s.kids.get(&at).and_then(|k| k.first()).filter(|k| s.dirs[**k as usize].size * 5 >= s.dirs[at as usize].size.max(1)) {
            opened.push(k);
            at = k;
        }
    }
    for id in opened {
        v.open.insert(id);
        v.stale = true;
        if !v.files.contains_key(&id) {
            cmds.push(Cmd::TreeFiles(t.id, id, s.path(id)));
        }
    }
    if v.mode != mode {
        v.mode = mode;
        v.picked.clear();
    }
}

fn covered(picked: &std::collections::HashMap<PathBuf, u64>, p: &std::path::Path) -> bool {
    !picked.is_empty() && p.ancestors().skip(1).any(|a| picked.contains_key(a))
}

fn commas(n: u64) -> String {
    let s = n.to_string();
    let mut o = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            o.push(',');
        }
        o.push(c);
    }
    o
}

fn percent(part: f32) -> String {
    let x = part * 100.0;
    if x > 0.0 && x < 0.1 { "<0.1%".into() } else { format!("{x:.1}%") }
}

pub fn dup(ui: &mut Ui, t: &mut Tab, p: usize, cmds: &mut Vec<Cmd>) {
    let View::Dup(groups) = &t.view else { return };
    if t.loading {
        waiting(ui, tr!("Searching: first by size, then both ends, then the whole file"));
        return;
    }
    if groups.is_empty() {
        waiting(ui, tr!("No duplicates"));
        return;
    }
    let waste: u64 = groups.iter().map(|g| g.waste()).sum();
    let picked: u64 = groups.iter().flat_map(|g| &g.files).filter(|e| t.sel.contains(&e.path)).map(|e| e.size).sum();
    // A fully ticked group would delete every copy, so stop it
    let wiped = groups.iter().filter(|g| g.files.iter().all(|e| t.sel.contains(&e.path))).count();
    let mut set = None;
    bar(ui, |ui| {
        ui.label(tr!("{0} groups, {1} wasted", groups.len(), human(waste)));
        if ui.button(tr!("Keep the oldest, tick the rest")).clicked() {
            set = Some(groups.iter().flat_map(|g| g.files[1..].iter().map(|e| e.path.clone())).collect());
        }
        if ui.button(tr!("Keep the newest")).clicked() {
            set = Some(groups.iter().flat_map(|g| g.files[..g.files.len() - 1].iter().map(|e| e.path.clone())).collect());
        }
        if !t.sel.is_empty() {
            if ui.button(tr!("Untick all")).clicked() {
                set = Some(Default::default());
            }
            let b = Button::new(RichText::new(tr!("Move {0} ticked files ({1}) to the recycle bin…", t.sel.len(), human(picked))).strong());
            if ui.add_enabled(wiped == 0, b).on_disabled_hover_text(tr!("{} groups are fully ticked. Keep at least one in each.", wiped)).clicked() {
                cmds.push(Cmd::AskDelete(t.sel.iter().cloned().collect()));
            }
        }
    });
    // Flatten to rows so that large results also draw only what is visible
    let mut rows: Vec<(usize, usize)> = Vec::new();
    for (g, x) in groups.iter().enumerate() {
        rows.push((g, usize::MAX));
        rows.extend((0..x.files.len()).map(|f| (g, f)));
    }
    let mut flip = None;
    egui::ScrollArea::vertical().id_salt(("dup", t.id)).auto_shrink(false).show_rows(ui, 23.0, rows.len(), |ui, range| {
        for (g, f) in rows[range].iter().copied() {
            let x = &groups[g];
            let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 23.0), Sense::click());
            let v = ui.visuals().clone();
            if f == usize::MAX {
                ui.painter().rect_filled(r, 0, v.faint_bg_color);
                text(ui, &tr!("{0} × {1}, {2} wasted", human(x.size), x.files.len(), human(x.waste())), r.left_center() + egui::vec2(8.0, 0.0), r.width(), v.weak_text_color(), 12.5);
                continue;
            }
            let e = &x.files[f];
            let on = t.sel.contains(&e.path);
            if tick(ui, r, on, ui.scope_id().with((g, f))) || resp.clicked() {
                flip = Some(e.path.clone());
            }
            let y = r.center().y;
            text(ui, &e.path.strip_prefix(&t.dir).unwrap_or(&e.path).to_string_lossy(), Pos2::new(r.left() + 32.0, y), r.width() - 170.0, v.text_color(), 13.0);
            text(ui, &when::show(e.modified), Pos2::new(r.right() - 128.0, y), 126.0, v.weak_text_color(), 12.0);
            if resp.double_clicked() {
                if let Some(d) = e.path.parent() {
                    cmds.push(Cmd::GoNew(p, d.into()));
                }
            }
        }
    });
    if let Some(s) = set {
        t.sel = s;
    }
    if let Some(x) = flip {
        if !t.sel.remove(&x) {
            t.sel.insert(x);
        }
    }
}

pub fn state_name(s: State) -> &'static str {
    match s {
        State::OnlyLeft => tr!("Left only"),
        State::OnlyRight => tr!("Right only"),
        State::LeftNewer => tr!("Left newer"),
        State::RightNewer => tr!("Right newer"),
        State::Differ => tr!("Different"),
        State::Same => tr!("Same"),
        State::Unknown => tr!("Unknown"),
    }
}

pub fn compare(ui: &mut Ui, t: &mut Tab, p: usize, cmds: &mut Vec<Cmd>) {
    let (loading, id) = (t.loading, t.id);
    let View::Compare(v) = &mut t.view else { return };
    bar(ui, |ui| {
        for (left, d) in [(true, &v.left), (false, &v.right)] {
            let n = d.components().count();
            let tail: PathBuf = d.components().skip(n.saturating_sub(2)).collect();
            let tail = tail.display();
            ui.label(if left { tr!("Left: {}", tail) } else { tr!("Right: {}", tail) }).on_hover_text(d.to_string_lossy());
        }
    });
    if loading {
        waiting(ui, tr!("Comparing"));
        return;
    }
    let count = |s: State| v.rows.iter().filter(|r| r.state == s).count();
    let same = count(State::Same);
    let differ = v.rows.len() - same;
    bar(ui, |ui| {
        ui.label(if differ == 0 { tr!("Both sides are identical").into() } else { tr!("{0} different, {1} the same", differ, same) });
        ui.checkbox(&mut v.show_same, tr!("Also list what is the same"));
        if ui.button(tr!("Tick what the right side lacks or has older")).clicked() {
            v.picked = v.rows.iter().enumerate().filter(|(_, r)| matches!(r.state, State::OnlyLeft | State::LeftNewer)).map(|x| x.0).collect();
        }
        if ui.button(tr!("The other way round")).clicked() {
            v.picked = v.rows.iter().enumerate().filter(|(_, r)| matches!(r.state, State::OnlyRight | State::RightNewer)).map(|x| x.0).collect();
        }
    });
    if !v.picked.is_empty() {
        bar(ui, |ui| {
            let n = v.picked.len();
            if ui.button(tr!("Copy {} to the right", n)).on_hover_text(tr!("What was on the right goes to the recycle bin first and can be put back")).clicked() {
                send(v, true, cmds);
            }
            if ui.button(tr!("Copy {} to the left", n)).on_hover_text(tr!("What was on the left goes to the recycle bin first and can be put back")).clicked() {
                send(v, false, cmds);
            }
            if ui.button(tr!("Untick")).clicked() {
                v.picked.clear();
            }
        });
    }
    if let Some((name, d)) = &v.diff {
        let mut close = false;
        bar(ui, |ui| {
            ui.strong(name);
            ui.colored_label(Color32::from_rgb(205, 80, 72), tr!("- left"));
            ui.colored_label(Color32::from_rgb(52, 150, 92), tr!("+ right"));
            close = ui.button(tr!("Back to list")).clicked();
        });
        egui::ScrollArea::both().id_salt(("diff", id)).auto_shrink(false).show_rows(ui, 17.0, d.len(), |ui, range| {
            for (m, line) in &d[range] {
                let (c, sign) = match m {
                    Mark::Left => (Color32::from_rgb(205, 80, 72), "- "),
                    Mark::Right => (Color32::from_rgb(52, 150, 92), "+ "),
                    Mark::Gap => (ui.visuals().weak_text_color(), ""),
                    Mark::Same => (ui.visuals().text_color(), "  "),
                };
                ui.add(egui::Label::new(RichText::new(format!("  {sign}{line}")).monospace().color(c)).extend());
            }
        });
        if close {
            v.diff = None;
        }
        return;
    }
    let rows: Vec<usize> = (0..v.rows.len()).filter(|i| v.show_same || v.rows[*i].state != State::Same).collect();
    egui::ScrollArea::vertical().id_salt(("cmp", id)).auto_shrink(false).show_rows(ui, 23.0, rows.len(), |ui, range| {
        for i in rows[range].iter().copied() {
            let x = &v.rows[i];
            let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 23.0), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(r, 0, ui.visuals().widgets.hovered.bg_fill.gamma_multiply(0.35));
            }
            let on = v.picked.contains(&i);
            if tick(ui, r, on, ui.scope_id().with(i)) {
                if on { v.picked.remove(&i); } else { v.picked.insert(i); }
            }
            let y = r.center().y;
            let c = match x.state {
                State::OnlyLeft | State::LeftNewer => Color32::from_rgb(66, 133, 224),
                State::OnlyRight | State::RightNewer => Color32::from_rgb(196, 128, 24),
                State::Differ | State::Unknown => Color32::from_rgb(214, 69, 61),
                State::Same => ui.visuals().weak_text_color(),
            };
            text(ui, state_name(x.state), Pos2::new(r.left() + 32.0, y), 92.0, c, 12.5);
            let dir = x.left.as_ref().or(x.right.as_ref()).is_some_and(|e| e.is_dir);
            text(ui, &if dir { tr!("{} (whole folder)", x.rel.display()) } else { x.rel.display().to_string() }, Pos2::new(r.left() + 130.0, y), r.width() - 286.0, ui.visuals().text_color(), 13.0);
            let size = |e: &Option<jfiles_core::fsx::Entry>| e.as_ref().filter(|e| !e.is_dir).map(|e| human(e.size)).unwrap_or("—".into());
            ui.painter().text(Pos2::new(r.right() - 10.0, y), Align2::RIGHT_CENTER, format!("{} | {}", size(&x.left), size(&x.right)), FontId::proportional(12.0), ui.visuals().weak_text_color());
            if let (true, Some(a), Some(b)) = (resp.clicked(), &x.left, &x.right) {
                if !a.is_dir && x.state != State::Same {
                    cmds.push(Cmd::Diff(p, a.path.clone(), b.path.clone()));
                }
            }
        }
    });
}

/// Keep relative places: everything going to one folder becomes one copy.
fn send(v: &CompareView, to_right: bool, cmds: &mut Vec<Cmd>) {
    let mut by: std::collections::BTreeMap<PathBuf, Vec<PathBuf>> = Default::default();
    for i in &v.picked {
        let r = &v.rows[*i];
        let (src, root) = if to_right { (&r.left, &v.right) } else { (&r.right, &v.left) };
        if let Some(e) = src {
            by.entry(root.join(r.rel.parent().unwrap_or(std::path::Path::new("")))).or_default().push(e.path.clone());
        }
    }
    for (to, from) in by {
        cmds.push(Cmd::Run(transfer(from, to, false, Clash::Replace)));
    }
}
