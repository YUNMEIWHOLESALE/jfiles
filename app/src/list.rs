//! The file list. Only the few dozen visible rows are drawn, so 100,000 files feel like 100.
use jfiles_core::tr;
use crate::app::Cmd;
use crate::os;
use crate::tab::{Sort, Tab, View};
use eframe::egui::{self, text::LayoutJob, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Ui};
use jfiles_core::{fsx::Entry, human, when};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub const ROW: f32 = 24.0;

pub struct Look<'a> {
    pub pane: usize,
    pub active: bool,
    pub dragging: bool,
    pub two: bool,
    pub sizes: &'a HashMap<PathBuf, u64>,
    pub cut: &'a HashSet<PathBuf>,
}

/// One line of text, ending in "…" when it does not fit.
pub fn text(ui: &Ui, s: &str, at: Pos2, width: f32, color: Color32, size: f32) {
    let mut job = LayoutJob::simple_singleline(s.to_owned(), FontId::proportional(size), color);
    job.wrap.max_width = width.max(1.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let g = ui.painter().layout_job(job);
    ui.painter().galley(at - egui::vec2(0.0, g.size().y / 2.0), g, color);
}

pub fn folder(p: &egui::Painter, at: Pos2, fade: f32) {
    let c = Color32::from_rgb(236, 178, 66).gamma_multiply(fade);
    p.rect_filled(Rect::from_min_size(at + egui::vec2(0.0, 1.0), egui::vec2(7.0, 4.0)), 1, c);
    p.rect_filled(Rect::from_min_size(at + egui::vec2(0.0, 3.0), egui::vec2(16.0, 11.0)), 2, c);
}

pub fn icon(ui: &Ui, e: &Entry, at: Pos2) {
    let p = ui.painter();
    let fade = if e.hidden || e.cloud { 0.5 } else { 1.0 };
    if e.is_dir {
        folder(p, at, fade);
    } else {
        let c = match e.ext().as_str() {
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "svg" | "psd" | "ai" | "heic" => Color32::from_rgb(76, 175, 120),
            "mp4" | "mov" | "mkv" | "avi" | "mp3" | "wav" | "m4a" => Color32::from_rgb(171, 98, 214),
            "xls" | "xlsx" | "csv" => Color32::from_rgb(34, 139, 87),
            "doc" | "docx" | "txt" | "md" => Color32::from_rgb(66, 133, 224),
            "pdf" | "ppt" | "pptx" => Color32::from_rgb(217, 83, 65),
            "zip" | "7z" | "rar" | "gz" | "tar" | "vhdx" | "iso" => Color32::from_rgb(158, 128, 88),
            _ => Color32::from_gray(140),
        }
        .gamma_multiply(fade);
        let r = Rect::from_min_size(at + egui::vec2(2.0, 0.0), egui::vec2(12.0, 15.0));
        p.rect(r, 2, c.gamma_multiply(0.25), Stroke::new(1.0, c), egui::StrokeKind::Inside);
        p.rect_filled(Rect::from_min_size(r.min + egui::vec2(0.0, 10.0), egui::vec2(12.0, 5.0)), 1, c);
    }
    if e.is_link {
        p.circle_filled(at + egui::vec2(14.0, 13.0), 3.5, Color32::from_rgb(60, 130, 230));
    }
}

pub fn kind(e: &Entry) -> String {
    if e.is_link {
        tr!("Link").into()
    } else if e.is_dir {
        tr!("Folder").into()
    } else {
        let x = e.ext().to_uppercase();
        if x.is_empty() { tr!("File").into() } else { x }
    }
}

/// Returns the folder under the pointer that a drag could drop into.
pub fn show(ui: &mut Ui, t: &mut Tab, look: &Look, hidden: bool, cmds: &mut Vec<Cmd>) -> Option<PathBuf> {
    let p = look.pane;
    let full = ui.available_width();
    let found = matches!(t.view, View::Found { .. });
    // When narrow, drop the kind first, then the time; the name always stays
    let (size_w, time_w) = (82.0, if full > if found { 430.0 } else { 360.0 } { 128.0 } else { 0.0 });
    let kind_w = if full > 520.0 && !found { 78.0 } else { 0.0 };
    let where_w = if found { ((full - size_w - time_w) * 0.4).min(460.0) } else { 0.0 };
    let name_w = (full - size_w - time_w - kind_w - where_w - 12.0).max(80.0);
    let x_where = name_w;
    let x_size = x_where + where_w;
    let x_time = x_size + size_w;
    let x_kind = x_time + time_w;

    let (head, _) = ui.allocate_exact_size(egui::vec2(full, 22.0), Sense::hover());
    ui.painter().rect_filled(head, 0, ui.visuals().faint_bg_color);
    let weak = ui.visuals().weak_text_color();
    let cols = [(tr!("Name"), Some(Sort::Name), 8.0, name_w), (tr!("Location"), None, x_where, where_w), (tr!("Size"), Some(Sort::Size), x_size, size_w), (tr!("Date modified"), Some(Sort::Time), x_time, time_w), (tr!("Kind"), Some(Sort::Kind), x_kind, kind_w)];
    for (label, sort, x, w) in cols {
        if w == 0.0 {
            continue;
        }
        let r = Rect::from_min_size(head.min + egui::vec2(x, 0.0), egui::vec2(w - 6.0, 22.0));
        let arrow = if sort == Some(t.sort) { if t.down { " ▼" } else { " ▲" } } else { "" };
        text(ui, &format!("{label}{arrow}"), r.left_center(), w, weak, 12.0);
        if let Some(s) = sort {
            if ui.interact(r, ui.scope_id().with(("head", x as i32)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                // For time and size, the first click gives newest or largest first
                t.down = if t.sort == s { !t.down } else { matches!(s, Sort::Size | Sort::Time) };
                t.sort = s;
                t.arrange(hidden);
            }
        }
    }

    let mut target = None;
    let area = ui.available_rect_before_wrap();
    let mouse = ui.input(|i| i.pointer.latest_pos()).filter(|m| area.contains(*m));
    if look.dragging && mouse.is_some() && !found {
        target = Some(t.dir.clone());
    }
    if t.rows.is_empty() {
        let s = match (&t.error, t.loading) {
            (Some(e), _) => e.clone(),
            (_, true) => if found { tr!("Searching…").into() } else { String::new() },
            _ if !t.filter.is_empty() => tr!("Nothing matches the filter").into(),
            _ => if found { tr!("Nothing found").into() } else { tr!("Empty folder").into() },
        };
        ui.painter().text(area.center_top() + egui::vec2(0.0, 60.0), Align2::CENTER_CENTER, s, FontId::proportional(14.0), weak);
    }

    let reveal = !t.rows.is_empty() && std::mem::take(&mut t.reveal);
    let scroll = egui::ScrollArea::vertical().id_salt(("list", t.id)).auto_shrink(false);
    scroll.show_viewport(ui, |ui, view| {
        ui.set_height(t.rows.len() as f32 * ROW);
        ui.set_width(full);
        let origin = ui.max_rect().min;
        if reveal {
            // Does not scroll when already visible
            let r = Rect::from_min_size(origin + egui::vec2(0.0, t.cursor as f32 * ROW), egui::vec2(10.0, ROW));
            ui.scroll_to_rect_animation(r, None, egui::style::ScrollAnimation::none());
        }
        let first = (view.min.y / ROW).floor().max(0.0) as usize;
        let last = ((view.max.y / ROW).ceil() as usize).min(t.rows.len());

        // The empty area below: click clears the selection, right-click opens the folder menu
        let back = ui.interact(area, ui.scope_id().with("back"), Sense::click());
        if back.clicked() {
            t.sel.clear();
        }
        back.context_menu(|ui| blank_menu(ui, t, p, cmds));

        let colors = ui.visuals().clone();
        for row in first..last {
            let Some(e) = t.entry(row).cloned() else { break };
            let r = Rect::from_min_size(origin + egui::vec2(0.0, row as f32 * ROW), egui::vec2(full, ROW));
            let resp = ui.interact(r, ui.scope_id().with(("row", row)), Sense::click_and_drag());
            let on = t.sel.contains(&e.path);
            let over = look.dragging && e.is_dir && mouse.is_some_and(|m| r.contains(m)) && !on;
            if over {
                target = Some(e.path.clone());
                ui.painter().rect_stroke(r.shrink(1.0), 3, Stroke::new(1.5, colors.selection.stroke.color), egui::StrokeKind::Inside);
            } else if on {
                ui.painter().rect_filled(r, 0, if look.active { colors.selection.bg_fill } else { colors.selection.bg_fill.gamma_multiply(0.5) });
            } else if resp.hovered() && !look.dragging {
                ui.painter().rect_filled(r, 0, colors.widgets.hovered.bg_fill.gamma_multiply(0.35));
            }
            let y = r.center().y;
            let fade = if look.cut.contains(&e.path) || e.hidden { 0.5 } else { 1.0 };
            let ink = if on { colors.selection.stroke.color } else { colors.text_color() }.gamma_multiply(fade);
            let dim = if on { ink.gamma_multiply(0.8) } else { weak };
            icon(ui, &e, Pos2::new(r.left() + 8.0, y - 8.0));
            text(ui, &e.name, Pos2::new(r.left() + 30.0, y), name_w - 38.0, ink, 14.0);
            if where_w > 0.0 {
                let w = e.path.parent().map(|d| d.strip_prefix(&t.dir).unwrap_or(d).to_string_lossy().into_owned()).unwrap_or_default();
                text(ui, &w, Pos2::new(r.left() + x_where, y), where_w - 10.0, dim, 12.5);
            }
            let size = if e.is_dir { look.sizes.get(&e.path).map(|n| human(*n)).unwrap_or_default() } else { human(e.size) };
            ui.painter().text(Pos2::new(r.left() + x_size + size_w - 14.0, y), Align2::RIGHT_CENTER, size, FontId::proportional(12.5), dim);
            if time_w > 0.0 {
                text(ui, &when::show(e.modified), Pos2::new(r.left() + x_time, y), time_w, dim, 12.5);
            }
            if kind_w > 0.0 {
                text(ui, &kind(&e), Pos2::new(r.left() + x_kind, y), kind_w - 8.0, dim, 12.5);
            }

            let m = ui.input(|i| i.modifiers);
            if resp.drag_started_by(egui::PointerButton::Primary) {
                if !on {
                    t.pick(row, false, false);
                }
                cmds.push(Cmd::Drag(t.paths()));
            }
            if resp.double_clicked() {
                cmds.push(Cmd::Open(p, e.clone()));
            } else if resp.clicked() {
                t.pick(row, m.command, m.shift);
            }
            if resp.middle_clicked() && e.is_dir {
                cmds.push(Cmd::GoNew(p, e.path.clone()));
            }
            if resp.secondary_clicked() && !t.sel.contains(&e.path) {
                t.pick(row, false, false);
            }
            resp.context_menu(|ui| item_menu(ui, t, &e, look, cmds));
        }
    });
    target
}

pub fn item(ui: &mut Ui, label: &str, key: &str) -> bool {
    let hit = ui.add(egui::Button::new(label).shortcut_text(key).min_size(egui::vec2(210.0, 0.0))).clicked();
    if hit {
        ui.close();
    }
    hit
}

fn item_menu(ui: &mut Ui, t: &mut Tab, e: &Entry, look: &Look, cmds: &mut Vec<Cmd>) {
    let p = look.pane;
    let many = t.sel.len() > 1;
    if item(ui, tr!("Open"), "Enter") {
        cmds.push(Cmd::Open(p, e.clone()));
    }
    if e.is_dir && item(ui, tr!("Open in new tab"), tr!("Middle click")) {
        cmds.push(Cmd::GoNew(p, e.path.clone()));
    }
    if matches!(t.view, View::Found { .. }) && item(ui, tr!("Go to its folder"), "") {
        if let Some(d) = e.path.parent() {
            cmds.push(Cmd::GoNew(p, d.into()));
        }
    }
    let dir = if e.is_dir { e.path.clone() } else { e.path.parent().unwrap_or(&t.dir).to_path_buf() };
    if item(ui, tr!("Open in VS Code"), "") && !os::vscode(&e.path) {
        cmds.push(Cmd::Say(tr!("VS Code was not found").into()));
    }
    if item(ui, tr!("Open terminal here"), "") {
        os::terminal(&dir);
    }
    ui.separator();
    if item(ui, tr!("Cut"), "Ctrl+X") {
        cmds.push(Cmd::Clip(p, true));
    }
    if item(ui, tr!("Copy"), "Ctrl+C") {
        cmds.push(Cmd::Clip(p, false));
    }
    if look.two && item(ui, tr!("Move to other pane"), "F6") {
        cmds.push(Cmd::ToOther(p, true));
    }
    if look.two && item(ui, tr!("Copy to other pane"), "F7") {
        cmds.push(Cmd::ToOther(p, false));
    }
    if item(ui, tr!("Copy path"), "Ctrl+Shift+C") {
        os::set_clip_text(t.paths().iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\n"));
    }
    ui.separator();
    if item(ui, if many { tr!("Batch rename…") } else { tr!("Rename…") }, "F2") {
        cmds.push(Cmd::AskRename(p));
    }
    if item(ui, tr!("Move to recycle bin…"), "Delete") {
        cmds.push(Cmd::AskDelete(t.paths()));
    }
    ui.separator();
    let dirs: Vec<PathBuf> = t.selected().into_iter().filter(|e| e.is_dir && !e.is_link).map(|e| e.path).collect();
    if !dirs.is_empty() && item(ui, tr!("Calculate size"), "") {
        cmds.push(Cmd::Measure(dirs.clone()));
    }
    if dirs.len() == 1 && item(ui, tr!("Analyze space"), "") {
        cmds.push(Cmd::Space(p, dirs[0].clone()));
    }
    if dirs.len() == 2 && item(ui, tr!("Compare these two folders"), "") {
        cmds.push(Cmd::Compare(dirs[0].clone(), dirs[1].clone()));
    }
    if dirs.len() == 1 && item(ui, tr!("Add to / remove from favorites"), "") {
        cmds.push(Cmd::Star(dirs[0].clone()));
    }
    if item(ui, tr!("Show in system file manager"), "") {
        os::reveal(&e.path);
    }
}

fn blank_menu(ui: &mut Ui, t: &mut Tab, p: usize, cmds: &mut Vec<Cmd>) {
    if item(ui, tr!("New folder…"), "Ctrl+Shift+N") {
        cmds.push(Cmd::AskNew(p, true));
    }
    if item(ui, tr!("New file…"), "") {
        cmds.push(Cmd::AskNew(p, false));
    }
    if item(ui, tr!("Paste"), "Ctrl+V") {
        cmds.push(Cmd::Paste(p));
    }
    ui.separator();
    if item(ui, tr!("Open terminal here"), "") {
        os::terminal(&t.dir);
    }
    if item(ui, tr!("Open in VS Code"), "") && !os::vscode(&t.dir) {
        cmds.push(Cmd::Say(tr!("VS Code was not found").into()));
    }
    if item(ui, tr!("Analyze space"), "") {
        cmds.push(Cmd::Space(p, t.dir.clone()));
    }
    if item(ui, tr!("Add to / remove from favorites"), "") {
        cmds.push(Cmd::Star(t.dir.clone()));
    }
    if item(ui, tr!("Refresh"), "F5") {
        cmds.push(Cmd::Refresh(p));
    }
}
