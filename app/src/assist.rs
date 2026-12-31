//! AI tidy: understand the folder as soon as it opens, then lead step by step to the end. A person always sees the plan before any file moves.
use jfiles_core::tr;
use crate::app::{find_title, App, Cmd};
use crate::home;
use crate::tab::{short, View};
use eframe::egui::{self, Button, Color32, CornerRadius, Frame, Key, RichText, Stroke, Ui};
use jfiles_core::{ai, fsx::Entry, human, ops, ops::Job, peek, sense, when, Progress};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{atomic::AtomicBool, Arc};
use std::time::Instant;

const RED: Color32 = Color32::from_rgb(214, 69, 61);
const BLUE: Color32 = Color32::from_rgb(38, 110, 205);

#[derive(Default)]
pub struct AiBox {
    pub input: String,
    pub busy: Option<(Arc<AtomicBool>, Instant)>,
    pub seq: u64,
    pub root: PathBuf,
    pub items: Vec<Entry>,
    /// The request this plan was made from; changes are appended to it
    pub asked: String,
    pub reply: Option<ai::Reply>,
    pub ticks: Vec<bool>,
    pub groups: Vec<Group>,
    pub error: Option<String>,
    /// The running plan: job id and its steps
    pub running: Option<(u64, Vec<ai::Step>, Arc<Progress>)>,
    pub result: Option<Outcome>,
    /// What was seen on this computer last time, reused when the plan changes
    pub seen: Option<Arc<peek::Seen>>,
    pub sense: Option<((u64, u64, usize), sense::Sense)>,
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum What {
    Into,
    Rename,
    Empty,
    /// Copies confirmed identical whose original stays
    Copy,
    Trash,
}

/// Steps of the plan that go to the same place
pub struct Group {
    pub what: What,
    pub dir: PathBuf,
    pub fresh: bool,
    pub steps: Vec<usize>,
}

pub struct Outcome {
    pub journal: PathBuf,
    pub dirs: Vec<(PathBuf, usize)>,
    pub renamed: usize,
    pub binned: usize,
    pub failed: usize,
}

/// Group by destination, most files first, deletions last.
pub fn group(steps: &[ai::Step], same: &HashMap<PathBuf, PathBuf>) -> Vec<Group> {
    let bin: HashSet<&PathBuf> = steps.iter().filter(|s| s.act == ai::Act::Trash).filter_map(|s| s.item.as_ref().map(|e| &e.path)).collect();
    let mut out: Vec<Group> = Vec::new();
    let mut at: HashMap<(u8, PathBuf), usize> = HashMap::new();
    for (i, s) in steps.iter().enumerate() {
        let (what, dir) = match (&s.act, &s.item) {
            (ai::Act::Mkdir(d), _) => (What::Empty, d.clone()),
            (ai::Act::Move(to), Some(e)) if to.parent() == e.path.parent() => (What::Rename, PathBuf::new()),
            (ai::Act::Move(to), _) => (What::Into, to.parent().unwrap_or(Path::new("")).to_path_buf()),
            (ai::Act::Trash, Some(e)) if same.get(&e.path).is_some_and(|k| !bin.contains(k)) => (What::Copy, PathBuf::new()),
            (ai::Act::Trash, _) => (What::Trash, PathBuf::new()),
        };
        let n = *at.entry((what as u8, dir.clone())).or_insert_with(|| {
            out.push(Group { what, fresh: what == What::Into && !dir.is_dir(), dir, steps: vec![] });
            out.len() - 1
        });
        out[n].steps.push(i);
    }
    out.sort_by_key(|g| (g.what as u8, std::cmp::Reverse(g.steps.len())));
    out
}

pub fn copies(seen: &peek::Seen, items: &[Entry]) -> HashMap<PathBuf, PathBuf> {
    seen.copies.iter().filter_map(|(a, b)| Some((items.get(*a)?.path.clone(), items.get(*b)?.path.clone()))).collect()
}

pub fn outcome(steps: &[ai::Step], r: &ops::Report, gone: &HashSet<PathBuf>) -> Outcome {
    let made: HashSet<&PathBuf> = r.made.iter().collect();
    let mut dirs: HashMap<PathBuf, usize> = HashMap::new();
    let mut o = Outcome { journal: r.journal.clone(), dirs: vec![], renamed: 0, binned: 0, failed: r.errors.len() };
    for s in steps {
        match (&s.act, &s.item) {
            (ai::Act::Move(to), Some(e)) if made.contains(to) => {
                if to.parent() == e.path.parent() {
                    o.renamed += 1;
                } else if let Some(d) = to.parent() {
                    *dirs.entry(d.into()).or_default() += 1;
                }
            }
            (ai::Act::Trash, Some(e)) if gone.contains(&e.path) => o.binned += 1,
            _ => {}
        }
    }
    o.dirs = dirs.into_iter().collect();
    o.dirs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    o
}

impl App {
    /// Take a look once the folder is read; the same list is only counted once.
    pub fn look(&mut self) {
        let t = self.panes[self.active].tab();
        if !matches!(t.view, View::Folder) || t.loading {
            self.ai.sense = None;
            return;
        }
        let key = (t.id, t.generation, t.rows.len());
        if self.ai.sense.as_ref().is_none_or(|s| s.0 != key) {
            let v: Vec<Entry> = t.rows.iter().map(|i| t.all[*i as usize].clone()).collect();
            self.ai.sense = Some((key, sense::look(&v, when::now())));
        }
    }

    pub fn tips(&self) -> usize {
        self.ai.sense.as_ref().map_or(0, |s| s.1.tips.len())
    }
}

fn wide(ui: &mut Ui, on: bool, s: String) -> bool {
    let b = Button::new(RichText::new(s).size(15.0).strong().color(Color32::WHITE)).fill(BLUE).min_size(egui::vec2(ui.available_width(), 36.0));
    ui.vertical_centered_justified(|ui| ui.add_enabled(on, b).clicked()).inner
}

fn para(ui: &mut Ui, s: impl Into<RichText>) {
    ui.add(egui::Label::new(s.into()).wrap().selectable(true));
}

fn steps_bar(ui: &mut Ui, now: usize) {
    ui.horizontal(|ui| {
        for (i, s) in [tr!("1 Choose"), tr!("2 Check the plan"), tr!("3 Done")].iter().enumerate() {
            if i > 0 {
                ui.weak("›");
            }
            let t = RichText::new(*s).size(14.0);
            ui.label(if i == now { t.strong().color(ui.visuals().hyperlink_color) } else { t.weak() });
        }
    });
    ui.add_space(6.0);
}

pub fn show(app: &mut App, ui: &mut Ui, cmds: &mut Vec<Cmd>) {
    let now = if app.ai.result.is_some() || app.ai.running.is_some() { 2 } else { (app.ai.busy.is_some() || app.ai.reply.is_some()) as usize };
    steps_bar(ui, now);
    if let Some((_, steps, pr)) = &app.ai.running {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(tr!("Tidying {0} / {1}", pr.files.load(std::sync::atomic::Ordering::Relaxed), steps.len()));
        });
    } else if app.ai.result.is_some() {
        finished(app, ui, cmds);
    } else if let Some((_, since)) = &app.ai.busy {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(tr!("{0} is thinking, {1} s", app.set.who.name(), since.elapsed().as_secs())).size(15.0));
        });
        ui.add_space(4.0);
        if app.set.peek == Some(true) {
            para(ui, tr!("Looking at thumbnails and how documents begin before deciding."));
        }
        para(ui, if app.set.who == ai::Who::Agy { tr!("Gemini may take 1 to 3 minutes.") } else { tr!("More files take longer.") });
        para(ui, tr!("No file has been touched yet. You will see the plan first."));
        ui.add_space(6.0);
        if ui.button(tr!("Stop")).clicked() {
            cmds.push(Cmd::StopAi);
        }
    } else if app.ai.reply.is_some() {
        plan(app, ui, cmds);
    } else {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| start(app, ui, cmds));
    }
}

fn start(app: &mut App, ui: &mut Ui, cmds: &mut Vec<Cmd>) {
    let t = app.panes[app.active].tab();
    let picked = t.sel.len();
    let mut whole = false;
    let folder = matches!(t.view, View::Folder);
    let auto = match &t.view {
        View::Space(_) => (tr!("What could I clean up?"), "Say what takes space and is probably not needed, biggest first, with reasons. Explain only, no actions."),
        View::Compare(_) => (tr!("Explain the differences"), "In a few sentences: how the two sides differ, which one is newer, what to watch out for. Explain only, no actions."),
        _ => (tr!("Suggest how to tidy"), sense::AUTO),
    };
    if let Some(e) = &app.ai.error {
        para(ui, RichText::new(e).color(RED));
        para(ui, tr!("Try again, or choose another AI below. No file was touched."));
        ui.add_space(8.0);
    }
    if let (true, Some((_, s))) = (folder, &app.ai.sense) {
        ui.label(RichText::new(tr!("“{}” right now", short(&t.dir))).size(16.0).strong());
        para(ui, tr!("{0} files, {1} folders, {2} in files", s.files, s.dirs, human(s.size)));
        if !s.kinds.is_empty() {
            para(ui, RichText::new(s.kinds.iter().take(5).map(|k| format!("{} {}", jfiles_core::lang::t(k.0), k.1)).collect::<Vec<_>>().join(tr!(", "))).weak());
        }
        ui.add_space(10.0);
    }
    if picked > 0 && t.is_list() {
        para(ui, RichText::new(tr!("You selected {} items. Only these will be tidied.", picked)).strong());
        whole = ui.button(tr!("Use the whole folder")).clicked();
        ui.add_space(6.0);
    }
    let have = !app.installed.is_empty();
    // The user decides whether contents may be seen; ask first if they have not chosen
    if folder && app.set.peek.is_none() && have {
        ui.label(RichText::new(tr!("Choose once: how much may the AI see?")).size(15.0).strong());
        let mut pick = None;
        if wide(ui, true, tr!("Names and contents (better sorting)").into()) {
            pick = Some(true);
        }
        para(ui, RichText::new(tr!("Thumbnails and the first lines of documents go to the AI you choose. Contents are never sent when the name looks like a password, key, ID or bank book.")).weak());
        ui.add_space(4.0);
        if ui.button(tr!("Names only")).clicked() {
            pick = Some(false);
        }
        para(ui, RichText::new(tr!("Only names, sizes and dates are sent. You can change this below at any time.")).weak());
        if pick.is_some() {
            app.set.peek = pick;
            app.save();
        }
        return;
    }
    if wide(ui, have, auto.0.into()) {
        cmds.push(Cmd::AskAi(auto.1.into(), false));
    }
    para(ui, RichText::new(tr!("You see the plan first. Files change only when you say so.")).weak());

    if let (true, 0, Some((_, s))) = (folder, picked, &app.ai.sense) {
        ui.add_space(10.0);
        ui.label(RichText::new(if s.tips.is_empty() { tr!("Looks tidy. Nothing needs sorting.") } else { tr!("Or pick something I noticed") }).size(15.0).strong());
        for tip in &s.tips {
            Frame::new().fill(ui.visuals().extreme_bg_color).stroke(Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color)).corner_radius(CornerRadius::same(6)).inner_margin(9).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new(&tip.title).size(14.5).strong());
                para(ui, RichText::new(&tip.why).weak());
                let ask = matches!(tip.act, sense::Do::Ask(_));
                if ui.add_enabled(have || !ask, Button::new(if ask { tr!("See plan") } else { tr!("Find them") })).clicked() {
                    match &tip.act {
                        sense::Do::Ask(q) => cmds.push(Cmd::AskAi(q.clone(), false)),
                        sense::Do::Dup => {
                            cmds.push(Cmd::Dup(app.active, 1));
                            app.hint = Some(home::hint(home::Task::Dup));
                        }
                    }
                }
            });
        }
    }
    ui.add_space(10.0);
    ui.label(RichText::new(tr!("Or say it yourself")).size(15.0).strong());
    if let Some(q) = ask_line(&mut app.ai.input, ui, tr!("e.g. one folder per customer"), tr!("Send"), have) {
        cmds.push(Cmd::AskAi(q, false));
    }
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        ui.weak(tr!("AI to use"));
        for w in ai::Who::ALL {
            let on = app.installed.contains(&w);
            if ui.add_enabled(on, Button::selectable(app.set.who == w, w.name())).on_disabled_hover_text(tr!("Not installed on this computer")).clicked() {
                app.set.who = w;
                app.save();
            }
        }
    });
    let t = app.panes[app.active].tab();
    let n = if picked > 0 { picked } else { t.rows.len() };
    let more = if t.is_list() && n > ai::MAX_ITEMS { tr!("Many files here. The first {} are looked at each time.", ai::MAX_ITEMS) } else { String::new() };
    if let Some(mut on) = app.set.peek {
        if ui.checkbox(&mut on, tr!("Let the AI see thumbnails and how documents begin")).changed() {
            app.set.peek = Some(on);
            app.save();
        }
        let note = match (on, app.set.who.sees()) {
            (true, true) => tr!("Contents are never sent when the name looks like a password, key, ID or bank book."),
            (true, false) => tr!("Gemini cannot see pictures, only how documents begin. Choose Claude or Codex for pictures."),
            _ => tr!("Only names, sizes and dates are sent now."),
        };
        para(ui, RichText::new(format!("{note}{more}")).weak());
    }
    if whole {
        let p = app.active;
        app.panes[p].tab().sel.clear();
    }
}

/// One line of input and a button; Ctrl+Enter also sends.
fn ask_line(input: &mut String, ui: &mut Ui, hint: &str, go: &str, on: bool) -> Option<String> {
    let e = ui.add_enabled(on, egui::TextEdit::multiline(input).hint_text(hint).desired_rows(2).desired_width(f32::INFINITY));
    let key = e.has_focus() && ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter));
    let ready = on && !input.trim().is_empty();
    ((ui.add_enabled(ready, Button::new(go)).clicked() || key) && ready).then(|| std::mem::take(input).trim().to_string())
}

fn plan(app: &mut App, ui: &mut Ui, cmds: &mut Vec<Cmd>) {
    let a = &mut app.ai;
    let Some(r) = &a.reply else { return };
    let count = |w: &[What]| a.groups.iter().filter(|g| w.contains(&g.what)).flat_map(|g| &g.steps).filter(|i| a.ticks[**i]).count();
    let (moves, names, bins) = (count(&[What::Into]), count(&[What::Rename]), count(&[What::Trash, What::Copy]));
    let n = a.ticks.iter().filter(|t| **t).count();
    let empty = r.steps.is_empty();
    ui.label(RichText::new(if empty { tr!("The AI's answer").into() } else { tr!("“{}” could be tidied like this", short(&a.root)) }).size(16.0).strong());
    let (mut run, mut again) = (false, false);
    // The buttons stay at the bottom so they can be found under any long list
    egui::Panel::bottom("plan-foot").frame(Frame::new().inner_margin(egui::Margin { top: 8, ..Default::default() })).show(ui, |ui| {
        if !empty {
            let mut say = Vec::new();
            for (k, s) in [(moves, tr!("move {}", moves)), (names, tr!("rename {}", names)), (bins, tr!("recycle {}", bins))] {
                if k > 0 {
                    say.push(s);
                }
            }
            let rest = a.items.len().saturating_sub(moves + names + bins);
            para(ui, tr!("{0}; the other {1} stay as they are.", if say.is_empty() { tr!("Nothing ticked yet").into() } else { say.join(tr!(", ")) }, rest));
            run = wide(ui, n > 0, tr!("Do it").into());
            para(ui, RichText::new(tr!("Not happy with the result? Everything can be put back in one go.")).weak());
            ui.add_space(4.0);
        }
        if let Some(q) = ask_line(&mut a.input, ui, if empty { tr!("Anything else to ask?") } else { tr!("What should change? e.g. leave the PDFs") }, if empty { tr!("Send") } else { tr!("Plan again with this") }, true) {
            cmds.push(Cmd::AskAi(q, true));
        }
        again = ui.button(tr!("No thanks, go back")).clicked();
    });
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        para(ui, RichText::new(&r.answer).size(14.0));
        if let Some(s) = a.seen.as_ref().filter(|s| s.pictures + s.papers > 0) {
            para(ui, RichText::new(tr!("Looked inside: pictures {0}, documents {1}.", s.pictures, s.papers)).weak());
        }
        if let Some(q) = &r.search {
            if ui.button(tr!("Search with this ({})", find_title(q))).clicked() {
                cmds.push(Cmd::Find(app.active, q.clone(), find_title(q)));
            }
        }
        ui.add_space(8.0);
        for (gi, g) in a.groups.iter().enumerate() {
            let rel = g.dir.strip_prefix(&a.root).unwrap_or(&g.dir).to_string_lossy().into_owned();
            let on = g.steps.iter().filter(|i| a.ticks[**i]).count();
            let (title, color) = match g.what {
                What::Into if rel.is_empty() => (tr!("Back into “{}”", short(&a.root)), None),
                What::Into if g.fresh => (tr!("Into new folder “{}”", rel), None),
                What::Into => (tr!("Into “{}”", rel), None),
                What::Rename => (tr!("Rename files").into(), None),
                What::Empty => (tr!("Create empty folder “{}”", rel), None),
                What::Copy => (tr!("Recycle duplicates (contents checked identical, originals stay)").into(), Some(RED)),
                What::Trash => (tr!("Suggested for the recycle bin (tick what you agree with)").into(), Some(RED)),
            };
            let mut text = RichText::new(tr!("{0} × {1}", title, g.steps.len())).size(14.5).strong();
            if let Some(c) = color {
                text = text.color(c);
            }
            ui.horizontal_top(|ui| {
                let mut all = on == g.steps.len();
                let some = on > 0 && !all;
                if ui.add(egui::Checkbox::new(&mut all, "").indeterminate(some)).on_hover_text(tr!("Include this whole group")).changed() {
                    g.steps.iter().for_each(|i| a.ticks[*i] = all);
                }
                ui.vertical(|ui| {
                    if g.what == What::Empty {
                        para(ui, text);
                        return;
                    }
                    egui::CollapsingHeader::new(text).id_salt(("group", a.seq, gi)).default_open(g.what == What::Trash || a.groups.len() == 1).show(ui, |ui| {
                        for i in &g.steps {
                            let s = &r.steps[*i];
                            let Some(e) = &s.item else { continue };
                            let new = match &s.act {
                                ai::Act::Move(to) => to.file_name().map(|n| n.to_string_lossy().into_owned()).filter(|n| *n != e.name),
                                _ => None,
                            };
                            let line = match (new, s.why.is_empty()) {
                                (Some(n), _) => format!("{} → {n}", e.name),
                                (None, true) => e.name.clone(),
                                (None, false) => tr!("{0} ({1})", e.name, s.why),
                            };
                            ui.horizontal_top(|ui| {
                                ui.checkbox(&mut a.ticks[*i], "");
                                ui.add(egui::Label::new(line).wrap());
                            });
                        }
                    });
                });
            });
        }
        if !r.refused.is_empty() {
            ui.add_space(6.0);
            egui::CollapsingHeader::new(RichText::new(tr!("{} steps cannot be done and were skipped", r.refused.len())).weak()).id_salt("refused").show(ui, |ui| {
                for x in &r.refused {
                    para(ui, RichText::new(x).weak());
                }
            });
        }
    });
    if again {
        (a.reply, a.groups) = (None, vec![]);
    } else if run {
        cmds.push(Cmd::RunPlan);
    }
}

fn finished(app: &mut App, ui: &mut Ui, cmds: &mut Vec<Cmd>) {
    let Some(o) = &app.ai.result else { return };
    let undo = app.undoable.iter().any(|u| u.0 == o.journal);
    let moved: usize = o.dirs.iter().map(|d| d.1).sum();
    let mut again = false;
    egui::Panel::bottom("done-foot").frame(Frame::new().inner_margin(egui::Margin { top: 8, ..Default::default() })).show(ui, |ui| {
        if app.panes[app.active].tab().dir != app.ai.root && ui.button(tr!("← Back to “{}”", short(&app.ai.root))).clicked() {
            cmds.push(Cmd::Go(app.active, app.ai.root.clone()));
        }
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(undo, Button::new(tr!("Put everything back"))).clicked() {
                cmds.push(Cmd::Undo(o.journal.clone()));
                again = true;
            }
            if ui.button(tr!("Good, tidy something else")).clicked() {
                again = true;
            }
        });
    });
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.label(RichText::new(tr!("All tidied")).size(18.0).strong());
        let (named, binned) = (o.renamed, o.binned);
        for (n, s) in [(moved, tr!("Moved {}", moved)), (named, tr!("rename {}", named)), (binned, tr!("Recycled {}", binned))] {
            if n > 0 {
                para(ui, s);
            }
        }
        if o.failed > 0 {
            para(ui, RichText::new(tr!("{} did not work and stayed where they were", o.failed)).color(RED));
        }
        if !o.dirs.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new(tr!("Click to see where things went")).size(15.0).strong());
            for (d, n) in &o.dirs {
                let name = d.strip_prefix(&app.ai.root).ok().filter(|r| !r.as_os_str().is_empty()).map_or_else(|| short(d), |r| r.to_string_lossy().into_owned());
                if ui.add(Button::new(tr!("{0} × {1}", name, n)).min_size(egui::vec2(ui.available_width(), 30.0))).clicked() {
                    cmds.push(Cmd::Go(app.active, d.clone()));
                }
            }
        }
    });
    if again {
        app.ai.result = None;
    }
}

/// Run the ticked steps; destinations are created as needed, so no empty folders have to be made first.
pub fn chosen(r: ai::Reply, ticks: &[bool]) -> (Vec<ai::Step>, Job) {
    let steps: Vec<ai::Step> = r.steps.into_iter().zip(ticks).filter(|x| *x.1).map(|x| x.0).collect();
    (steps.clone(), Job::Plan { label: tr!("AI tidy, {} steps", steps.len()), steps })
}

/// Folders that receive files are created on their own, so a separate "create" would be redundant.
pub fn tidy(r: &mut ai::Reply) {
    let to: Vec<PathBuf> = r.steps.iter().filter_map(|s| if let ai::Act::Move(p) = &s.act { Some(p.clone()) } else { None }).collect();
    r.steps.retain(|s| !matches!(&s.act, ai::Act::Mkdir(d) if to.iter().any(|t| t.starts_with(d))));
}


#[cfg(test)]
mod tests {
    use super::*;
    use jfiles_core::ai::{Act, Step};

    fn mv(from: &str, to: &str) -> Step {
        let p = PathBuf::from(from);
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        Step { act: Act::Move(to.into()), item: Some(Entry { name, path: p, is_dir: false, is_link: false, size: 1, modified: 0, created: 0, hidden: false, cloud: false }), why: String::new() }
    }

    #[test]
    fn a_plan_reads_as_groups_and_the_result_counts_only_what_happened() {
        let mk = |d: &str| Step { act: Act::Mkdir(d.into()), item: None, why: String::new() };
        let mut bin = mv("r/z.tmp", "x");
        bin.act = Act::Trash;
        let mut r = ai::Reply { steps: vec![mk("r/圖"), mk("r/空"), bin, mv("r/a.txt", "r/A.txt"), mv("r/b.doc", "r/文/b.doc"), mv("r/1.jpg", "r/圖/1.jpg"), mv("r/2.jpg", "r/圖/2.jpg")], ..Default::default() };
        tidy(&mut r);
        assert_eq!(r.steps.len(), 6);
        let g = group(&r.steps, &HashMap::new());
        let v: Vec<_> = g.iter().map(|g| (g.what, g.steps.len())).collect();
        assert_eq!(v, [(What::Into, 2), (What::Into, 1), (What::Rename, 1), (What::Empty, 1), (What::Trash, 1)]);
        let rep = ops::Report { made: vec!["r/圖".into(), "r/圖/1.jpg".into(), "r/A.txt".into()], errors: vec!["x".into()], ..Default::default() };
        let o = outcome(&r.steps, &rep, &["r/z.tmp".into()].into());
        assert_eq!((o.dirs, o.renamed, o.binned, o.failed), (vec![("r/圖".into(), 1)], 1, 1, 1));
    }
}
