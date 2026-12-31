//! Home page: first ask what to do, then where. Usable without knowing the toolbar.
use jfiles_core::{key, tr};
use crate::app::{App, Cmd, Layout, Right};
use crate::list::text;
use crate::tab::short;
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, Ui};
use jfiles_core::{human, lang, scan, when};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq)]
pub enum Task {
    Space,
    Find,
    Recent,
    Dup,
    Move,
    Compare,
    Ai,
    Browse,
}

const ALL: [(Task, &str, &str); 8] = [
    (Task::Space, key!("See what takes up space"), key!("Biggest first. Tick what can go.")),
    (Task::Find, key!("Find files"), key!("Part of a name, a type or a date is enough")),
    (Task::Recent, key!("See recent changes"), key!("Changed in the last 7 days, newest first")),
    (Task::Dup, key!("Find duplicates"), key!("Identical contents. Keep one of each")),
    (Task::Move, key!("Move files"), key!("Two folders side by side, just drag across")),
    (Task::Compare, key!("Compare two folders"), key!("What is missing, what is newer")),
    (Task::Ai, key!("Tidy with AI"), key!("It suggests a plan, you decide")),
    (Task::Browse, key!("Just browse files"), key!("Like any file manager")),
];

/// The hint shown at the top while doing this task.
pub fn hint(t: Task) -> &'static str {
    match t {
        Task::Space => tr!("Biggest at the top. Click a folder to look inside. Tick what you want to clear, then press the recycle bin button above."),
        Task::Find => tr!("Type part of the name above and press Find. Double-click a result to open it."),
        Task::Recent => tr!("Newest at the top. Double-click to open; right-click to go to its folder."),
        Task::Dup => tr!("Each group holds identical files. Press “Keep the oldest, tick the rest”, check it, then send them to the recycle bin."),
        Task::Move => tr!("Drag files to the other pane to move them. Hold Ctrl to copy. Made a mistake? Press Undo."),
        Task::Compare => tr!("Open one folder in each pane, then press “Compare both sides” above."),
        Task::Ai => tr!("This folder has already been checked, on the right. Press “Suggest how to tidy” or pick a problem. Files change only after you press “Do it”."),
        Task::Browse => tr!("Click to select, double-click to open, right-click for more."),
    }
}

/// Icon sheet: eight in a row, light on top, dark below. Source is art/icons.py.
fn icons(app: &mut App, ctx: &egui::Context) -> egui::TextureId {
    app.icons
        .get_or_insert_with(|| {
            let p = image::load_from_memory(include_bytes!("../art/icons.png")).expect("built-in icons").to_rgba8();
            let img = egui::ColorImage::from_rgba_unmultiplied([p.width() as usize, p.height() as usize], &p);
            let o = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
            ctx.load_texture("icons", img, o)
        })
        .id()
}

fn card(ui: &mut Ui, w: f32, title: &str, note: &str, icon: Option<(egui::TextureId, usize)>) -> bool {
    let (r, resp) = ui.allocate_exact_size(egui::vec2(w, if note.is_empty() { 46.0 } else { 88.0 }), Sense::click());
    let v = ui.visuals();
    let on = resp.hovered();
    let edge = if on { Color32::from_rgb(84, 146, 230) } else { v.widgets.noninteractive.bg_stroke.color };
    ui.painter().rect(r, 8, v.extreme_bg_color, Stroke::new(if on { 2.0 } else { 1.0 }, edge), egui::StrokeKind::Inside);
    let mut x = r.left() + 18.0;
    if let Some((tex, i)) = icon {
        let at = Rect::from_center_size(Pos2::new(r.left() + 46.0, r.center().y), egui::Vec2::splat(58.0));
        let (u, y) = (i as f32 / 8.0, if v.dark_mode { 0.5 } else { 0.0 });
        ui.painter().image(tex, at, Rect::from_min_size(Pos2::new(u, y), egui::vec2(0.125, 0.5)), Color32::WHITE);
        x = r.left() + 90.0;
    }
    let room = r.right() - 12.0 - x;
    if note.is_empty() {
        text(ui, title, Pos2::new(x, r.center().y), room, v.text_color(), 15.0);
    } else {
        text(ui, title, Pos2::new(x, r.top() + 31.0), room, v.strong_text_color(), 17.0);
        text(ui, note, Pos2::new(x, r.top() + 58.0), room, v.weak_text_color(), 13.5);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Two columns; returns which one was clicked.
fn cards(ui: &mut Ui, items: &[(String, String)], pics: Option<(egui::TextureId, &[usize])>) -> Option<usize> {
    let gap = 14.0;
    let w = ((ui.available_width() - gap) / 2.0).min(400.0);
    let mut hit = None;
    ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
    for (row, pair) in items.chunks(2).enumerate() {
        ui.horizontal(|ui| {
            for (i, (t, n)) in pair.iter().enumerate() {
                if card(ui, w, t, n, pics.map(|p| (p.0, p.1[row * 2 + i]))) {
                    hit = Some(row * 2 + i);
                }
            }
        });
    }
    hit
}

pub fn show(app: &mut App, ui: &mut Ui, cmds: &mut Vec<Cmd>) {
    let full = ui.available_rect_before_wrap();
    let inner = Rect::from_min_max(full.min + egui::vec2(40.0, 34.0), full.max - egui::vec2(30.0, 10.0));
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    egui::ScrollArea::vertical().auto_shrink(false).show(&mut ui, |ui| match app.asking {
        None => {
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr!("What would you like to do?")).size(26.0).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| languages(app, ui));
            });
            ui.add_space(16.0);
            let list: Vec<_> = ALL.iter().filter(|t| t.0 != Task::Ai || !app.installed.is_empty()).collect();
            let items: Vec<_> = list.iter().map(|t| (lang::t(t.1).to_string(), lang::t(t.2).to_string())).collect();
            let at: Vec<usize> = list.iter().map(|t| ALL.iter().position(|x| x.0 == t.0).unwrap()).collect();
            let tex = icons(app, ui.ctx());
            if let Some(i) = cards(ui, &items, Some((tex, &at))) {
                pick(app, list[i].0, cmds);
            }
            ui.add_space(12.0);
            ui.weak(tr!("Or just click a folder on the left. Every step can be undone, and deleted files go to the recycle bin first."));
        }
        Some(t) => {
            let title = ALL.iter().find(|x| x.0 == t).map(|x| lang::t(x.1)).unwrap_or_default();
            if ui.button(tr!("← Back")).clicked() {
                app.asking = None;
            }
            ui.add_space(10.0);
            ui.label(RichText::new(tr!("{}: where?", title)).size(24.0).strong());
            ui.add_space(14.0);
            let home = jfiles_core::home();
            let mut v: Vec<(String, PathBuf)> = Vec::new();
            for (n, d) in [(tr!("Desktop"), "Desktop"), (tr!("Downloads"), "Downloads"), (tr!("Documents"), "Documents"), (tr!("Pictures"), "Pictures")] {
                v.push((n.into(), home.join(d)));
            }
            v.extend(app.set.stars.iter().map(|d| (tr!("Favorite: {}", short(d)), d.clone())));
            // Whole drives only for tasks that can scan them
            if matches!(t, Task::Space | Task::Find | Task::Recent) {
                v.extend(app.drives.iter().filter(|d| d.total > 0).map(|d| (tr!("All of {0} ({1} free)", d.label, human(d.free)), d.path.clone())));
            }
            let last = app.panes[0].tab().dir.clone();
            if last != home && !v.iter().any(|x| x.1 == last) {
                v.push((tr!("Last opened: {}", short(&last)), last));
            }
            let items: Vec<_> = v.iter().map(|x| (x.0.clone(), String::new())).collect();
            if let Some(i) = cards(ui, &items, None) {
                begin(app, t, v.swap_remove(i).1, cmds);
            }
            ui.add_space(10.0);
            ui.weak(tr!("For another folder, choose “Just browse files”, go there, then use the buttons at the top."));
        }
    });
}

fn languages(app: &mut App, ui: &mut Ui) {
    let now = lang::code();
    let name = lang::LANGS.iter().find(|l| l.code == now).map_or("", |l| l.name);
    egui::ComboBox::from_id_salt("lang").selected_text(name).show_ui(ui, |ui| {
        for l in &lang::LANGS {
            if ui.selectable_label(l.code == now, l.name).clicked() && l.code != now {
                lang::set(l.code);
                app.set.lang = Some(l.code.into());
                crate::os::fonts(ui.ctx());
            }
        }
    });
}

fn pick(app: &mut App, t: Task, cmds: &mut Vec<Cmd>) {
    match t {
        Task::Move | Task::Compare => {
            app.set_layout(Layout::Two);
            open(app, t);
        }
        Task::Browse => {
            app.set_layout(Layout::One);
            open(app, t);
        }
        _ => app.asking = Some(t),
    }
    let _ = cmds;
}

fn begin(app: &mut App, t: Task, dir: PathBuf, cmds: &mut Vec<Cmd>) {
    app.set_layout(Layout::One);
    match t {
        Task::Space => cmds.push(Cmd::Space(0, dir)),
        Task::Recent => {
            cmds.push(Cmd::Go(0, dir));
            cmds.push(Cmd::Find(0, scan::Query { after: Some(when::days_ago(6)), ..Default::default() }, tr!("Changed in the last 7 days").into()));
        }
        Task::Dup => {
            cmds.push(Cmd::Go(0, dir));
            cmds.push(Cmd::Dup(0, 1 << 20));
        }
        _ => cmds.push(Cmd::Go(0, dir)),
    }
    if t == Task::Find {
        (app.find.open, app.find.fresh) = (true, true);
    }
    app.set.right = match t {
        Task::Ai => Right::Ai,
        Task::Space | Task::Dup => Right::Off,
        _ => Right::Info,
    };
    open(app, t);
}

fn open(app: &mut App, t: Task) {
    app.active = 0;
    app.home = false;
    app.asking = None;
    app.hint = Some(hint(t));
}

pub fn hint_bar(app: &mut App, ui: &mut Ui) {
    let Some(s) = app.hint else { return };
    let fill = ui.visuals().selection.bg_fill;
    egui::Panel::top("hint").frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(12, 7))).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(tr!("Got it")).clicked() {
                    app.hint = None;
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(RichText::new(s).size(14.5)).wrap()));
            });
        });
    });
}
