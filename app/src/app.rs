//! State and flow. The view only produces `Cmd`, background work only sends back `Msg`, and both end up here. The UI thread never touches the disk.
use jfiles_core::tr;
use crate::tab::{short, CompareView, Sort, SpaceView, Tab, View};
use crate::assist::{self, AiBox};
use crate::{list, os, side, views};
use eframe::egui::{self, Context, Event, Key, Modifiers, Pos2, Rect};
use jfiles_core::{ai, compare, dup, fsx, fsx::Entry, ops, ops::Clash, ops::Job, peek, recycle, scan, text, when, Progress};
use notify::Watcher;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub enum Cmd {
    Go(usize, PathBuf),
    GoNew(usize, PathBuf),
    Back(usize),
    Ahead(usize),
    Up(usize),
    Refresh(usize),
    PickTab(usize, usize),
    CloseTab(usize, usize),
    Open(usize, Entry),
    Transfer { from: Vec<PathBuf>, to: PathBuf, moving: bool },
    Run(Job),
    AskDelete(Vec<PathBuf>),
    AskRename(usize),
    AskNew(usize, bool),
    Clip(usize, bool),
    Paste(usize),
    ToOther(usize, bool),
    Measure(Vec<PathBuf>),
    Find(usize, scan::Query, String),
    Space(usize, PathBuf),
    TreeFiles(u64, u32, PathBuf),
    FindKind(usize, String),
    Dup(usize, u64),
    Compare(PathBuf, PathBuf),
    ShowRows(usize, String, Vec<Entry>),
    Diff(usize, PathBuf, PathBuf),
    Drag(Vec<PathBuf>),
    Undo(PathBuf),
    Say(String),
    /// What to ask, and whether it changes the previous plan
    AskAi(String, bool),
    RunPlan,
    StopAi,
    Star(PathBuf),
}

pub enum Msg {
    Listed(u64, u64, Result<Vec<Entry>, String>),
    Drives(Vec<fsx::Drive>, Option<(u64, u64)>),
    Done(u64, ops::Report, Vec<PathBuf>),
    Space(u64, u64, Box<scan::Space>),
    TreeFiles(u64, u32, Vec<Entry>),
    Dup(u64, u64, Vec<dup::Group>),
    Rows(u64, u64, Vec<compare::Row>),
    FoundAll(u64, u64, u64),
    Sized(PathBuf, u64),
    Clash(Vec<PathBuf>, PathBuf, bool, usize),
    Ai(u64, Arc<peek::Seen>, Result<String, String>),
    Preview(PathBuf, Preview),
    Changed(PathBuf),
    Diff(u64, String, Vec<(text::Mark, String)>),
    Undoable(Vec<(PathBuf, String, i64)>),
}

pub enum Preview {
    Text(String, bool),
    Picture(egui::ColorImage, [u32; 2]),
    Nothing(String),
}

pub enum Shown {
    Text(String, bool),
    Picture(egui::TextureHandle, [u32; 2]),
    Nothing(String),
}

pub enum Dialog {
    Delete(Vec<PathBuf>),
    Clash { from: Vec<PathBuf>, to: PathBuf, moving: bool, count: usize },
    Rename { path: PathBuf, text: String, fresh: bool },
    Batch { items: Vec<Entry>, spec: jfiles_core::rename::Spec },
    New { dir: PathBuf, text: String, folder: bool, fresh: bool },
    Report(ops::Report),
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Layout {
    One,
    Two,
    Rows,
    Four,
}
impl Layout {
    pub fn count(self) -> usize {
        match self {
            Layout::One => 1,
            Layout::Two | Layout::Rows => 2,
            Layout::Four => 4,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Right {
    Off,
    Info,
    Ai,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub layout: Layout,
    pub right: Right,
    pub panes: Vec<Vec<PathBuf>>,
    pub stars: Vec<PathBuf>,
    pub hidden: bool,
    pub who: ai::Who,
    /// May the AI see thumbnails and how documents begin? None means we have not asked yet
    pub peek: Option<bool>,
    pub sort: (Sort, bool),
    /// Interface language; follows the system until the user picks one
    pub lang: Option<String>,
}
impl Default for Settings {
    fn default() -> Self {
        Settings { layout: Layout::Two, right: Right::Info, panes: vec![], stars: vec![], hidden: false, who: ai::Who::Claude, peek: None, sort: (Sort::Name, false), lang: None }
    }
}

pub struct Pane {
    pub tabs: Vec<Tab>,
    pub cur: usize,
}
impl Pane {
    pub fn tab(&mut self) -> &mut Tab {
        &mut self.tabs[self.cur]
    }
}

pub struct Running {
    pub id: u64,
    pub label: String,
    pub pr: Arc<Progress>,
    pub since: Instant,
}

pub struct FindBox {
    pub open: bool,
    pub fresh: bool,
    pub q: scan::Query,
    pub from: String,
    pub to: String,
}

pub struct App {
    pub set: Settings,
    pub panes: Vec<Pane>,
    pub active: usize,
    pub rects: Vec<Rect>,
    pub drives: Vec<fsx::Drive>,
    pub bin: Option<(u64, u64)>,
    pub jobs: Vec<Running>,
    pub say: Option<(String, Instant)>,
    pub dialog: Option<Dialog>,
    pub sizes: HashMap<PathBuf, u64>,
    pub cut: HashSet<PathBuf>,
    pub drag: Option<Vec<PathBuf>>,
    pub drop_to: Option<PathBuf>,
    pub path_edit: Option<(usize, String, bool)>,
    pub ai: AiBox,
    pub find: FindBox,
    pub preview: Option<(PathBuf, Option<Shown>)>,
    pub undoable: Vec<(PathBuf, String, i64)>,
    pub installed: Vec<ai::Who>,
    /// The home page; after picking a task, `asking` is the one still waiting for "where?"
    pub home: bool,
    pub asking: Option<crate::home::Task>,
    pub hint: Option<&'static str>,
    pub icons: Option<egui::TextureHandle>,
    typed: (String, Instant),
    let_go: bool,
    dirty: HashMap<PathBuf, Instant>,
    watch: Option<notify::RecommendedWatcher>,
    watched: HashSet<PathBuf>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    ctx: Context,
    next: u64,
    was_focused: bool,
    began: Option<Instant>,
    #[cfg(feature = "drive")]
    drive: Option<crate::drive::Drive>,
}

fn settings_file() -> PathBuf {
    jfiles_core::data_dir().join("settings.json")
}

impl App {
    pub fn new(ctx: &Context, args: Vec<PathBuf>, began: Instant) -> App {
        let set: Settings = std::fs::read_to_string(settings_file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        jfiles_core::lang::set(jfiles_core::lang::pick(&sys_locale::get_locale().unwrap_or_default()));
        if let Some(l) = &set.lang {
            jfiles_core::lang::set(l);
        }
        os::fonts(ctx);
        let (tx, rx) = channel();
        let home = jfiles_core::home();
        let mut next = 1;
        let mut panes = Vec::new();
        for i in 0..4 {
            let mut dirs = set.panes.get(i).cloned().unwrap_or_default();
            if let Some(a) = args.get(i) {
                dirs = vec![a.clone()];
            }
            if dirs.is_empty() {
                let d = home.join(if i == 1 { "Downloads" } else { "Desktop" });
                dirs.push(if d.is_dir() { d } else { home.clone() });
            }
            let tabs = dirs
                .into_iter()
                .map(|d| {
                    next += 1;
                    let mut t = Tab::new(next, d);
                    (t.sort, t.down) = set.sort;
                    t
                })
                .collect();
            panes.push(Pane { tabs, cur: 0 });
        }
        let (wtx, wctx) = (tx.clone(), ctx.clone());
        let watch = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
            let Ok(e) = e else { return };
            if matches!(e.kind, notify::EventKind::Access(_)) {
                return;
            }
            if let Some(d) = e.paths.first().and_then(|p| p.parent()) {
                let _ = wtx.send(Msg::Changed(d.to_path_buf()));
                wctx.request_repaint_after(Duration::from_millis(250));
            }
        })
        .ok();
        let at_home = args.is_empty();
        let mut app = App {
            home: at_home, asking: None, hint: None, icons: None,
            set, panes, active: 0, rects: vec![Rect::NOTHING; 4], drives: vec![], bin: None, jobs: vec![], say: None, dialog: None, sizes: HashMap::new(),
            cut: HashSet::new(), drag: None, drop_to: None, path_edit: None, ai: AiBox::default(),
            find: FindBox { open: false, fresh: false, q: Default::default(), from: String::new(), to: String::new() },
            preview: None, undoable: vec![], installed: ai::Who::ALL.into_iter().filter(|w| w.find().is_some()).collect(), typed: (String::new(), Instant::now()), let_go: false,
            dirty: HashMap::new(), watch, watched: HashSet::new(), tx, rx, ctx: ctx.clone(), next: next + 1, was_focused: true, began: Some(began),
            #[cfg(feature = "drive")]
            drive: crate::drive::Drive::load(),
        };
        app.load_visible();
        app.load_drives();
        app.load_undo();
        app
    }

    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// Run in the background, then send the result back and wake the UI.
    fn bg(&self, f: impl FnOnce() -> Msg + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let m = f();
            let _ = tx.send(m);
            ctx.request_repaint();
        });
    }

    fn load_drives(&self) {
        self.bg(|| Msg::Drives(fsx::drives(), recycle::bin_size()));
    }
    /// Only list a folder's own files when it is opened in the tree.
    fn tree_files(&self, tab: u64, at: u32, dir: PathBuf) {
        self.bg(move || {
            let mut v = fsx::list(&dir).unwrap_or_default();
            v.retain(|e| !e.is_dir);
            // Cloud-only files take no space here, same as in the totals
            v.iter_mut().filter(|e| e.cloud).for_each(|e| e.size = 0);
            Msg::TreeFiles(tab, at, v)
        });
    }
    fn load_undo(&self) {
        self.bg(|| Msg::Undoable(ops::history(20)));
    }

    /// Tabs not read yet; only visible ones are loaded.
    fn load_visible(&mut self) {
        for p in 0..self.set.layout.count() {
            let t = self.panes[p].tab();
            if matches!(t.view, View::Folder) && t.generation == 0 {
                self.load(p);
            }
        }
        self.rewatch();
    }

    fn load(&mut self, p: usize) {
        let t = self.panes[p].tab();
        if !matches!(t.view, View::Folder) {
            return;
        }
        t.generation += 1;
        t.loading = true;
        let (id, generation, dir) = (t.id, t.generation, t.dir.clone());
        self.bg(move || Msg::Listed(id, generation, fsx::list(&dir).map_err(|e| ops::why(&e))));
    }

    fn rewatch(&mut self) {
        let n = self.set.layout.count();
        let want: HashSet<PathBuf> = self.panes[..n]
            .iter()
            .map(|p| &p.tabs[p.cur])
            .filter(|t| matches!(t.view, View::Folder) && !fsx::is_network(&t.dir))
            .map(|t| t.dir.clone())
            .collect();
        let Some(w) = self.watch.as_mut() else { return };
        for d in self.watched.difference(&want) {
            let _ = w.unwatch(d);
        }
        for d in want.difference(&self.watched) {
            let _ = w.watch(d, notify::RecursiveMode::NonRecursive);
        }
        self.watched = want;
    }

    fn go(&mut self, p: usize, dir: PathBuf, keep: bool) {
        let t = self.panes[p].tab();
        t.stop();
        if keep && t.dir != dir && matches!(t.view, View::Folder) {
            t.back.push(t.dir.clone());
            t.ahead.clear();
        }
        // When going up, select the folder we came from
        t.want = if t.dir.parent() == Some(&dir) { vec![t.dir.clone()] } else { vec![] };
        t.dir = dir;
        t.view = View::Folder;
        t.all.clear();
        t.rows.clear();
        t.sel.clear();
        t.filter.clear();
        t.error = None;
        t.cursor = 0;
        t.reveal = true;
        self.active = p;
        self.path_edit = None;
        self.load(p);
        self.rewatch();
        self.save();
    }

    fn new_tab(&mut self, p: usize, dir: PathBuf, view: View) -> (u64, Arc<Progress>) {
        let id = self.id();
        let mut t = Tab::new(id, dir);
        (t.sort, t.down) = self.set.sort;
        t.view = view;
        let pr = Arc::new(Progress::default());
        t.work = Some(pr.clone());
        t.loading = true;
        let pane = &mut self.panes[p];
        pane.tabs.insert(pane.cur + 1, t);
        pane.cur += 1;
        self.active = p;
        (id, pr)
    }

    fn tab_by(&mut self, id: u64, generation: u64) -> Option<&mut Tab> {
        self.panes.iter_mut().flat_map(|p| &mut p.tabs).find(|t| t.id == id && t.generation == generation)
    }

    pub fn save(&mut self) {
        self.set.panes = self
            .panes
            .iter()
            .map(|p| p.tabs.iter().filter(|t| matches!(t.view, View::Folder)).map(|t| t.dir.clone()).collect())
            .collect();
        let f = settings_file();
        if let Ok(s) = serde_json::to_string_pretty(&self.set) {
            let _ = std::fs::create_dir_all(f.parent().unwrap());
            // Write next to it, then swap, so a power cut never leaves half a settings file
            let tmp = f.with_extension("tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, &f);
            }
        }
    }

    pub fn tell(&mut self, s: impl Into<String>) {
        self.say = Some((s.into(), Instant::now()));
        self.ctx.request_repaint_after(Duration::from_secs(6));
    }

    fn run(&mut self, job: Job) -> (u64, Arc<Progress>) {
        let id = self.id();
        let pr = Arc::new(Progress::default());
        let back = pr.clone();
        self.jobs.push(Running { id, label: job.label(), pr: pr.clone(), since: Instant::now() });
        let gone = match &job {
            Job::Recycle(v) => v.clone(),
            Job::Move { from, .. } => from.clone(),
            Job::Rename(v) => v.iter().map(|x| x.0.clone()).collect(),
            Job::Plan { steps, .. } => steps.iter().filter_map(|s| s.item.as_ref().map(|e| e.path.clone())).collect(),
            _ => vec![],
        };
        self.bg(move || {
            let r = ops::run(job, &pr);
            Msg::Done(id, r, gone.into_iter().filter(|p| !fsx::exists(p)).collect())
        });
        (id, back)
    }

    fn receive(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Listed(id, generation, r) => {
                    let hidden = self.set.hidden;
                    let Some(t) = self.tab_by(id, generation) else { continue };
                    match r {
                        Ok(v) => t.loaded(v, hidden),
                        Err(e) => {
                            t.loaded(vec![], hidden);
                            t.error = Some(e);
                        }
                    }
                    if let Some(b) = self.began.take() {
                        if std::env::var_os("JFILES_TIMING").is_some() {
                            let _ = std::fs::write(jfiles_core::data_dir().join("timing.txt"), format!("{}", b.elapsed().as_millis()));
                        }
                    }
                }
                Msg::Drives(d, b) => (self.drives, self.bin) = (d, b),
                Msg::Undoable(v) => self.undoable = v,
                Msg::Changed(d) => {
                    self.dirty.entry(d).or_insert_with(Instant::now);
                }
                Msg::Done(id, r, gone) => self.done(id, r, gone),
                Msg::Space(id, generation, s) => {
                    if let Some(t) = self.tab_by(id, generation) {
                        t.loading = false;
                        if let View::Space(v) = &mut t.view {
                            let root = s.root.clone();
                            **v = SpaceView { space: Some(*s), open: [0].into(), mode: v.mode, ..Default::default() };
                            self.tree_files(id, 0, root);
                        }
                    }
                }
                Msg::TreeFiles(id, dir, files) => {
                    if let Some(View::Space(v)) = self.panes.iter_mut().flat_map(|p| &mut p.tabs).find(|t| t.id == id).map(|t| &mut t.view) {
                        v.files.insert(dir, files);
                        v.stale = true;
                    }
                }
                Msg::Dup(id, generation, g) => {
                    if let Some(t) = self.tab_by(id, generation) {
                        t.loading = false;
                        t.view = View::Dup(g);
                    }
                }
                Msg::Rows(id, generation, rows) => {
                    if let Some(t) = self.tab_by(id, generation) {
                        t.loading = false;
                        if let View::Compare(v) = &mut t.view {
                            v.rows = rows;
                        }
                    }
                }
                Msg::FoundAll(id, generation, denied) => {
                    if let Some(t) = self.tab_by(id, generation) {
                        t.loading = false;
                        if denied > 0 {
                            t.error = Some(tr!("No permission to read {} folders", denied));
                        }
                    }
                }
                Msg::Sized(p, n) => {
                    self.sizes.insert(p, n);
                }
                Msg::Clash(from, to, moving, count) => {
                    if count == 0 {
                        self.run(transfer(from, to, moving, Clash::Skip));
                    } else {
                        self.dialog = Some(Dialog::Clash { from, to, moving, count });
                    }
                }
                Msg::Ai(seq, seen, r) => {
                    if seq != self.ai.seq {
                        continue;
                    }
                    self.ai.busy = None;
                    match r.and_then(|t| ai::parse(&t, &self.ai.root, &self.ai.items)) {
                        Ok(mut r) => {
                            assist::tidy(&mut r);
                            let same = assist::copies(&seen, &self.ai.items);
                            self.ai.groups = assist::group(&r.steps, &same);
                            self.ai.seen = Some(seen);
                            // Deletions start unticked; a person has to tick them
                            self.ai.ticks = r.steps.iter().map(|s| s.act != ai::Act::Trash).collect();
                            self.ai.reply = Some(r);
                        }
                        Err(e) => self.ai.error = Some(e),
                    }
                }
                Msg::Preview(p, v) => {
                    if self.preview.as_ref().is_some_and(|x| x.0 == p) {
                        let s = match v {
                            Preview::Text(s, cut) => Shown::Text(s, cut),
                            Preview::Nothing(s) => Shown::Nothing(s),
                            Preview::Picture(i, wh) => Shown::Picture(self.ctx.load_texture("preview", i, Default::default()), wh),
                        };
                        self.preview = Some((p, Some(s)));
                    }
                }
                Msg::Diff(id, name, d) => {
                    for t in self.panes.iter_mut().flat_map(|p| &mut p.tabs).filter(|t| t.id == id) {
                        if let View::Compare(v) = &mut t.view {
                            v.diff = Some((name.clone(), d.clone()));
                        }
                    }
                }
            }
        }
    }

    fn done(&mut self, id: u64, r: ops::Report, gone: Vec<PathBuf>) {
        self.jobs.retain(|j| j.id != id);
        self.cut.clear();
        let hidden = self.set.hidden;
        let gone: HashSet<PathBuf> = gone.into_iter().collect();
        if let Some((_, steps, _)) = self.ai.running.take_if(|x| x.0 == id) {
            self.ai.result = Some(assist::outcome(&steps, &r, &gone));
        }
        let mut redo = None;
        for (p, pane) in self.panes.iter_mut().enumerate() {
            for t in &mut pane.tabs {
                match &mut t.view {
                    View::Folder => {
                        let here: Vec<PathBuf> = r.made.iter().filter(|m| m.parent() == Some(&t.dir)).cloned().collect();
                        if !here.is_empty() {
                            t.want = here;
                        }
                        t.generation = 0; // Read again next time it is shown
                    }
                    View::Found { .. } if !gone.is_empty() => {
                        t.all.retain(|e| !gone.contains(&e.path));
                        t.arrange(hidden);
                    }
                    View::Space(v) => {
                        if !gone.is_empty() {
                            v.forget(&gone);
                        }
                    }
                    View::Dup(g) => {
                        for x in g.iter_mut() {
                            x.files.retain(|e| !gone.contains(&e.path));
                        }
                        g.retain(|x| x.files.len() > 1);
                        t.sel.retain(|x| !gone.contains(x));
                    }
                    View::Compare(v) => redo = Some((p, t.id, v.left.clone(), v.right.clone())),
                    _ => {}
                }
            }
        }
        if let Some((_, id, l, rt)) = redo {
            self.recompare(id, l, rt);
        }
        self.load_visible();
        self.load_drives();
        self.load_undo();
        let mut s = vec![tr!("{0}: {1} done", r.label, r.done)];
        if r.skipped > 0 {
            s.push(tr!("{} skipped", r.skipped));
        }
        if !r.errors.is_empty() {
            s.push(tr!("{} failed", r.errors.len()));
        }
        for n in r.notes.iter().take(2) {
            s.push(n.clone());
        }
        self.tell(s.join(" · "));
        if !r.errors.is_empty() {
            self.dialog = Some(Dialog::Report(r));
        }
    }

    fn recompare(&mut self, id: u64, l: PathBuf, r: PathBuf) {
        let pr = Arc::new(Progress::default());
        let Some(t) = self.panes.iter_mut().flat_map(|p| &mut p.tabs).find(|t| t.id == id) else { return };
        t.stop();
        t.work = Some(pr.clone());
        t.loading = true;
        t.generation += 1;
        if let View::Compare(v) = &mut t.view {
            v.picked.clear();
        }
        let generation = t.generation;
        self.bg(move || Msg::Rows(id, generation, compare::compare(&l, &r, false, &pr)));
    }

    fn apply(&mut self, c: Cmd, frame: &eframe::Frame) {
        match c {
            Cmd::Go(p, d) => self.go(p, d, true),
            Cmd::GoNew(p, d) => {
                self.new_tab(p, d, View::Folder);
                let t = self.panes[p].tab();
                t.work = None;
                self.load_visible();
                self.save();
            }
            Cmd::Back(p) => {
                let t = self.panes[p].tab();
                if !matches!(t.view, View::Folder) {
                    let d = t.dir.clone();
                    self.go(p, d, false);
                } else if let Some(d) = t.back.pop() {
                    t.ahead.push(t.dir.clone());
                    self.go(p, d, false);
                }
            }
            Cmd::Ahead(p) => {
                let t = self.panes[p].tab();
                if let Some(d) = t.ahead.pop() {
                    t.back.push(t.dir.clone());
                    self.go(p, d, false);
                }
            }
            Cmd::Up(p) => {
                if let Some(d) = self.panes[p].tab().dir.parent().map(Path::to_path_buf) {
                    self.go(p, d, true);
                }
            }
            Cmd::Refresh(p) => {
                self.sizes.clear();
                self.load(p);
                let t = self.panes[p].tab();
                if let (View::Space(v), false) = (&mut t.view, t.loading) {
                    v.space = None;
                    let pr = Arc::new(Progress::default());
                    (t.work, t.loading) = (Some(pr.clone()), true);
                    t.generation += 1;
                    let (id, generation, dir) = (t.id, t.generation, t.dir.clone());
                    self.bg(move || Msg::Space(id, generation, Box::new(scan::space(&dir, &pr))));
                }
                self.load_drives();
            }
            Cmd::PickTab(p, i) => {
                self.panes[p].cur = i;
                self.active = p;
                self.load_visible();
            }
            Cmd::CloseTab(p, i) => {
                let pane = &mut self.panes[p];
                if pane.tabs.len() > 1 {
                    pane.tabs.remove(i);
                    if pane.cur > i || pane.cur == pane.tabs.len() {
                        pane.cur -= 1;
                    }
                    self.load_visible();
                    self.save();
                } else if !matches!(pane.tab().view, View::Folder) {
                    let d = pane.tab().dir.clone();
                    self.go(p, d, false);
                }
            }
            Cmd::Open(p, e) => {
                if e.is_dir {
                    self.go(p, e.path, true);
                } else if let Err(x) = open::that_detached(&e.path) {
                    self.tell(tr!("Cannot open {0}: {1}", e.name, x));
                }
            }
            Cmd::Transfer { from, to, moving } => {
                // Look for name clashes in the background first, ask only if there are any
                self.bg(move || {
                    let n = from
                        .iter()
                        .filter(|f| f.parent() != Some(&to))
                        .filter(|f| f.file_name().is_some_and(|n| fsx::exists(&to.join(n))))
                        .count();
                    Msg::Clash(from, to, moving, n)
                });
            }
            Cmd::Run(j) => drop(self.run(j)),
            Cmd::AskDelete(v) => {
                if !v.is_empty() {
                    self.dialog = Some(Dialog::Delete(v));
                }
            }
            Cmd::AskRename(p) => {
                let mut v = self.panes[p].tab().selected();
                if v.len() == 1 {
                    let e = v.remove(0);
                    self.dialog = Some(Dialog::Rename { text: e.name, path: e.path, fresh: true });
                } else if v.len() > 1 {
                    let spec = jfiles_core::rename::Spec { start: 1, digits: 2, ..Default::default() };
                    self.dialog = Some(Dialog::Batch { items: v, spec });
                }
            }
            Cmd::AskNew(p, folder) => {
                let dir = self.panes[p].tab().dir.clone();
                self.dialog = Some(Dialog::New { dir, text: if folder { tr!("New folder") } else { tr!("New file.txt") }.into(), folder, fresh: true });
            }
            Cmd::Clip(p, cut) => {
                let v = self.panes[p].tab().paths();
                if !v.is_empty() && os::set_clip_files(&v) {
                    self.tell(if cut { tr!("Cut {} items", v.len()) } else { tr!("Copied {} items", v.len()) });
                    self.cut = if cut { v.into_iter().collect() } else { HashSet::new() };
                }
            }
            Cmd::Paste(p) => {
                let from = os::clip_files();
                if from.is_empty() {
                    self.tell(tr!("No files on the clipboard"));
                    return;
                }
                let to = self.panes[p].tab().dir.clone();
                // If the clipboard changed since, the earlier "cut" no longer counts
                let moving = !self.cut.is_empty() && from.len() == self.cut.len() && from.iter().all(|f| self.cut.contains(f));
                self.apply(Cmd::Transfer { from, to, moving }, frame);
            }
            Cmd::ToOther(p, moving) => {
                let n = self.set.layout.count();
                let from = self.panes[p].tab().paths();
                if n < 2 || from.is_empty() {
                    return;
                }
                let to = self.panes[(p + 1) % n].tab().dir.clone();
                self.apply(Cmd::Transfer { from, to, moving }, frame);
            }
            Cmd::Measure(v) => {
                for p in v {
                    self.bg(move || {
                        let n = scan::space(&p, &Progress::default()).dirs[0].size;
                        Msg::Sized(p, n)
                    });
                }
            }
            Cmd::Find(p, q, title) => {
                let dir = self.panes[p].tab().dir.clone();
                let live = Arc::new(Mutex::new(Vec::new()));
                let (id, pr) = self.new_tab(p, dir.clone(), View::Found { title, live: live.clone(), seen: 0 });
                let t = self.panes[p].tab();
                (t.sort, t.down) = (Sort::Time, true);
                self.bg(move || Msg::FoundAll(id, 0, scan::find(&dir, &q, &pr, &live, 100_000)));
            }
            Cmd::ShowRows(p, title, v) => {
                let dir = self.panes[p].tab().dir.clone();
                self.new_tab(p, dir, View::Found { title, live: Arc::new(Mutex::new(v)), seen: 0 });
                let t = self.panes[p].tab();
                (t.sort, t.down, t.loading) = (Sort::Size, true, false);
            }
            Cmd::Space(p, dir) => {
                let (id, pr) = self.new_tab(p, dir.clone(), View::Space(Default::default()));
                self.bg(move || Msg::Space(id, 0, Box::new(scan::space(&dir, &pr))));
            }
            Cmd::TreeFiles(id, at, dir) => self.tree_files(id, at, dir),
            Cmd::FindKind(p, ext) => {
                let title = tr!("Type: .{}", ext);
                self.apply(Cmd::Find(p, scan::Query { ext, deep: true, ..Default::default() }, title), frame);
                self.panes[p].tab().sort = Sort::Size;
            }
            Cmd::Dup(p, min) => {
                let dir = self.panes[p].tab().dir.clone();
                let (id, pr) = self.new_tab(p, dir.clone(), View::Dup(vec![]));
                self.bg(move || Msg::Dup(id, 0, dup::find(&dir, min, &pr)));
            }
            Cmd::Compare(l, r) => {
                let p = self.active;
                let v = CompareView { left: l.clone(), right: r.clone(), rows: vec![], show_same: false, picked: HashSet::new(), diff: None };
                let (id, _) = self.new_tab(p, l.clone(), View::Compare(v));
                self.recompare(id, l, r);
            }
            Cmd::Diff(p, a, b) => {
                let id = self.panes[p].tab().id;
                self.bg(move || {
                    let read = |p: &Path| text::read(p, 2 << 20).ok().flatten().map(|t| t.0);
                    let d = match (read(&a), read(&b)) {
                        (Some(x), Some(y)) => text::diff(&x, &y),
                        _ => vec![(text::Mark::Gap, tr!("Not a text file, so only “different” can be shown").into())],
                    };
                    Msg::Diff(id, short(&a), d)
                });
            }
            Cmd::Drag(v) => self.drag = Some(v),
            Cmd::Undo(p) => drop(self.run(Job::Undo(p))),
            Cmd::Say(s) => self.tell(s),
            Cmd::AskAi(q, change) => self.ask_ai(q, change),
            Cmd::RunPlan => {
                if let Some(r) = self.ai.reply.take() {
                    let (steps, job) = assist::chosen(r, &self.ai.ticks);
                    let (id, pr) = self.run(job);
                    self.ai.running = Some((id, steps, pr));
                    self.ai.groups.clear();
                }
            }
            Cmd::StopAi => {
                if let Some((stop, _)) = self.ai.busy.take() {
                    stop.store(true, Relaxed);
                    self.ai.seq += 1;
                }
            }
            Cmd::Star(d) => {
                if let Some(i) = self.set.stars.iter().position(|x| *x == d) {
                    self.set.stars.remove(i);
                } else {
                    self.set.stars.push(d);
                }
                self.save();
            }
        }
    }

    fn ask_ai(&mut self, ask: String, change: bool) {
        if ask.is_empty() || self.ai.busy.is_some() || self.ai.running.is_some() {
            return;
        }
        if change {
            return self.change_plan(ask);
        }
        let t = self.panes[self.active].tab();
        let root = t.dir.clone();
        let mut extra = String::new();
        let mut items = t.selected();
        if items.is_empty() && t.is_list() {
            items = t.rows.iter().take(ai::MAX_ITEMS + 1).map(|i| t.all[*i as usize].clone()).collect();
        }
        ai::order(&mut items);
        match &t.view {
            View::Space(v) => {
                if let Some(s) = &v.space {
                    extra += "\nThis is a disk usage report. Use it to say what takes the most space and what could be cleaned up (leave actions empty, the user ticks things themselves):\n";
                    let mut line = |id: u32, why: &str| {
                        let d = &s.dirs[id as usize];
                        extra += &format!("{}\t{}\t{} files\t{why}\n", jfiles_core::human(d.size), s.path(id).display().to_string().replace(['\n', '\r'], " "), d.files);
                    };
                    for id in s.kids.get(&0).into_iter().flatten().take(40) {
                        line(*id, "");
                        for k in s.kids.get(id).into_iter().flatten().take(6) {
                            line(*k, "");
                        }
                    }
                    for (id, r) in s.junk.iter().take(60) {
                        line(*id, &format!("can be regenerated: {}", r.what));
                    }
                }
            }
            View::Compare(v) => {
                extra += &format!("\nThis is a comparison of two folders (left {}, right {}):\n", v.left.display(), v.right.display());
                for r in v.rows.iter().filter(|r| r.state != compare::State::Same).take(400) {
                    extra += &format!("{}\t{}\n", views::state_name(r.state), r.rel.display().to_string().replace(['\n', '\r'], " "));
                }
            }
            _ => {}
        }
        self.ai.seen = None;
        self.send_ai(ask, root, items, extra);
    }

    /// Continue from the previous plan: same list, plus what it was going to do.
    fn change_plan(&mut self, ask: String) {
        let mut extra = String::from("\nYour previous answer:\n");
        if let Some(r) = &self.ai.reply {
            extra += &r.answer;
            extra += "\nYour previous plan (old name → new place):\n";
            for s in r.steps.iter() {
                let Some(e) = &s.item else { continue };
                let to = match &s.act {
                    ai::Act::Move(p) => p.strip_prefix(&self.ai.root).unwrap_or(p).display().to_string(),
                    _ => "trash".into(),
                };
                extra += &format!("{} → {to}\n", e.name.replace(['\n', '\r'], " "));
            }
        }
        let ask = format!("{}\nAfter seeing your previous plan, the user adds: {ask}\nIf files should be changed, list the complete actions again.", self.ai.asked);
        let (root, items) = (self.ai.root.clone(), std::mem::take(&mut self.ai.items));
        self.send_ai(ask, root, items, extra);
    }

    fn send_ai(&mut self, ask: String, root: PathBuf, items: Vec<Entry>, extra: String) {
        self.ai.asked = ask.clone();
        self.ai.result = None;
        self.ai.seq += 1;
        self.ai.root = root.clone();
        self.ai.items = items.clone();
        self.ai.reply = None;
        self.ai.error = None;
        let stop = Arc::new(AtomicBool::new(false));
        self.ai.busy = Some((stop.clone(), Instant::now()));
        let (seq, who) = (self.ai.seq, self.set.who);
        let (seen, deep) = (self.ai.seen.clone(), self.set.peek == Some(true));
        self.bg(move || {
            // Look on this computer first, then ask; a changed plan reuses what was seen
            let seen = seen.unwrap_or_else(|| Arc::new(peek::gather(&items, deep, deep && who.sees(), &stop)));
            let text = ai::prompt(&ask, &root, &items, &format!("{extra}{}", seen.notes));
            let r = ai::ask(who, &text, seen.sheet.as_deref(), &stop);
            Msg::Ai(seq, seen, r)
        });
    }

    /// Selection changed, so change the preview.
    fn want_preview(&mut self) {
        if self.set.right != Right::Info {
            return;
        }
        let t = self.panes[self.active].tab();
        let one = if t.is_list() && t.sel.len() == 1 { t.entry(t.cursor).filter(|e| t.sel.contains(&e.path)).cloned() } else { None };
        let now = self.preview.as_ref().map(|p| &p.0);
        if one.as_ref().map(|e| &e.path) == now {
            return;
        }
        let Some(e) = one else {
            self.preview = None;
            return;
        };
        self.preview = Some((e.path.clone(), None));
        if e.is_dir {
            self.preview = Some((e.path, Some(Shown::Nothing(String::new()))));
        } else if e.cloud {
            self.preview = Some((e.path, Some(Shown::Nothing(tr!("This file is only in the cloud. A preview would download it, so it was not read.").into()))));
        } else {
            self.bg(move || {
                let v = peek(&e);
                Msg::Preview(e.path, v)
            });
        }
    }

    fn keys(&mut self, ctx: &Context, cmds: &mut Vec<Cmd>) {
        if self.home || ctx.egui_wants_keyboard_input() || self.dialog.is_some() || egui::Popup::is_any_open(ctx) {
            return;
        }
        let p = self.active;
        let hit = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        const C: Modifiers = Modifiers::COMMAND;
        const N: Modifiers = Modifiers::NONE;
        let cs = Modifiers::COMMAND | Modifiers::SHIFT;
        if hit(cs, Key::N) { cmds.push(Cmd::AskNew(p, true)) }
        if hit(cs, Key::C) {
            let v = self.panes[p].tab().paths();
            os::set_clip_text(v.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\n"));
            cmds.push(Cmd::Say(tr!("Copied {} paths", v.len())));
        }
        if hit(C, Key::C) { cmds.push(Cmd::Clip(p, false)) }
        if hit(C, Key::X) { cmds.push(Cmd::Clip(p, true)) }
        if hit(C, Key::V) { cmds.push(Cmd::Paste(p)) }
        if hit(C, Key::Z) {
            match self.undoable.first() {
                Some(u) => cmds.push(Cmd::Undo(u.0.clone())),
                None => cmds.push(Cmd::Say(tr!("Nothing to undo").into())),
            }
        }
        if hit(C, Key::T) {
            let d = self.panes[p].tab().dir.clone();
            cmds.push(Cmd::GoNew(p, d));
        }
        if hit(C, Key::W) { cmds.push(Cmd::CloseTab(p, self.panes[p].cur)) }
        if hit(C, Key::F) { (self.find.open, self.find.fresh) = (true, true) }
        if hit(C, Key::L) || hit(Modifiers::ALT, Key::D) {
            self.path_edit = Some((p, self.panes[p].tab().dir.to_string_lossy().into_owned(), true));
        }
        if hit(C, Key::H) { self.toggle_hidden() }
        if hit(Modifiers::ALT, Key::ArrowLeft) { cmds.push(Cmd::Back(p)) }
        if hit(Modifiers::ALT, Key::ArrowRight) { cmds.push(Cmd::Ahead(p)) }
        if hit(Modifiers::ALT, Key::ArrowUp) || hit(N, Key::Backspace) { cmds.push(Cmd::Up(p)) }
        if hit(N, Key::F5) { cmds.push(Cmd::Refresh(p)) }
        if hit(N, Key::F2) { cmds.push(Cmd::AskRename(p)) }
        if hit(N, Key::F6) { cmds.push(Cmd::ToOther(p, true)) }
        if hit(N, Key::F7) { cmds.push(Cmd::ToOther(p, false)) }
        if hit(N, Key::Tab) { self.active = (p + 1) % self.set.layout.count() }
        let page = ((self.rects[p].height() - 110.0) / list::ROW).max(1.0) as isize;
        let t = self.panes[p].tab();
        if !t.is_list() {
            return;
        }
        if hit(N, Key::Delete) { cmds.push(Cmd::AskDelete(t.paths())) }
        if hit(C, Key::A) { t.sel = t.rows.iter().map(|i| t.all[*i as usize].path.clone()).collect() }
        if hit(C, Key::I) {
            let all: Vec<PathBuf> = t.rows.iter().map(|i| t.all[*i as usize].path.clone()).collect();
            t.sel = all.into_iter().filter(|p| !t.sel.contains(p)).collect();
        }
        if hit(N, Key::Escape) { t.sel.clear() }
        if hit(N, Key::Enter) {
            if let Some(e) = t.entry(t.cursor).filter(|e| t.sel.contains(&e.path)) {
                cmds.push(Cmd::Open(p, e.clone()));
            }
        }
        for (k, by) in [(Key::ArrowDown, 1), (Key::ArrowUp, -1), (Key::PageDown, page), (Key::PageUp, -page), (Key::Home, isize::MIN / 2), (Key::End, isize::MAX / 2)] {
            for m in [Modifiers::SHIFT, N] {
                if hit(m, k) && !t.rows.is_empty() {
                    let fresh = t.sel.is_empty() && by.abs() == 1;
                    let to = if fresh { t.cursor } else { (t.cursor as isize).saturating_add(by).clamp(0, t.rows.len() as isize - 1) as usize };
                    t.pick(to, false, m == Modifiers::SHIFT);
                    t.reveal = true;
                }
            }
        }
        // Typing jumps to the name that starts with it
        let typed: String = ctx.input(|i| i.events.iter().filter_map(|e| if let Event::Text(s) = e { Some(s.as_str()) } else { None }).collect());
        if !typed.is_empty() {
            if self.typed.1.elapsed() > Duration::from_millis(900) {
                self.typed.0.clear();
            }
            self.typed.0 += &typed.to_lowercase();
            self.typed.1 = Instant::now();
            let want = &self.typed.0;
            if let Some(i) = t.rows.iter().position(|i| t.all[*i as usize].name.to_lowercase().starts_with(want.as_str())) {
                t.pick(i, false, false);
                t.reveal = true;
            }
        }
    }

    pub fn toggle_hidden(&mut self) {
        self.set.hidden = !self.set.hidden;
        let h = self.set.hidden;
        self.panes.iter_mut().flat_map(|p| &mut p.tabs).filter(|t| t.is_list()).for_each(|t| t.arrange(h));
        self.save();
    }

    pub fn set_layout(&mut self, l: Layout) {
        self.set.layout = l;
        self.active = self.active.min(l.count() - 1);
        self.load_visible();
        self.save();
    }

    /// While dragging: releasing performs it, leaving the window hands it to the system.
    fn dragging(&mut self, ctx: &Context, frame: &eframe::Frame, cmds: &mut Vec<Cmd>) {
        // Dragged in from outside
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            let at = os::cursor_in_window(crate::TITLE).map(|(x, y)| Pos2::new(x, y) / ctx.pixels_per_point());
            let p = at.and_then(|at| self.rects.iter().take(self.set.layout.count()).position(|r| r.contains(at))).unwrap_or(self.active);
            let to = self.panes[p].tab().dir.clone();
            if dropped.iter().any(|d| d.parent() != Some(&to)) {
                let moving = ctx.input(|i| i.modifiers.shift);
                cmds.push(Cmd::Transfer { from: dropped, to, moving });
            }
        }
        let Some(files) = &self.drag else { return };
        let (pos, down, mods, esc) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down(), i.modifiers, i.key_pressed(Key::Escape)));
        if esc {
            self.drag = None;
            return;
        }
        let outside = pos.is_none_or(|p| !ctx.content_rect().expand(1.0).contains(p));
        if down && outside && cfg!(any(windows, target_os = "macos")) {
            let files = self.drag.take().unwrap();
            os::drag_out(frame, files);
            self.let_go = true; // The system swallowed the mouse release, so give it to the UI on the next frame
            ctx.request_repaint();
            return;
        }
        let target = self.drop_to.take().filter(|t| !files.contains(t) && files.iter().any(|f| f.parent() != Some(t)));
        // Same drive moves by default, another drive copies; Ctrl always copies, Shift always moves
        let same = |t: &Path| files.first().is_some_and(|f| recycle::volume_root(&f.join("x")) == recycle::volume_root(&t.join("x")));
        let moving = target.as_deref().is_some_and(|t| if mods.command { false } else { mods.shift || same(t) });
        if down {
            if let Some(pos) = pos {
                let what = if files.len() == 1 { short(&files[0]) } else { tr!("{} items", files.len()) };
                let s = match &target {
                    Some(t) if moving => tr!("Move “{0}” to {1}", what, short(t)),
                    Some(t) => tr!("Copy “{0}” to {1}", what, short(t)),
                    None => what,
                };
                side::floating(ctx, pos, &s);
            }
        } else {
            let from = self.drag.take().unwrap();
            if let Some(to) = target {
                cmds.push(Cmd::Transfer { from, to, moving });
            }
        }
    }
}

pub fn transfer(from: Vec<PathBuf>, to: PathBuf, moving: bool, clash: Clash) -> Job {
    if moving { Job::Move { from, to, clash } } else { Job::Copy { from, to, clash } }
}

fn peek(e: &Entry) -> Preview {
    let ext = e.ext();
    if ["png", "jpg", "jpeg", "gif", "webp", "bmp"].contains(&ext.as_str()) {
        if e.size > 80 << 20 {
            return Preview::Nothing(tr!("The picture is too large to preview").into());
        }
        let img = image::ImageReader::open(&e.path).and_then(|r| r.with_guessed_format()).map_err(|e| e.to_string()).and_then(|r| r.decode().map_err(|e| e.to_string()));
        return match img {
            Ok(i) => {
                let wh = [i.width(), i.height()];
                let s = if wh[0].max(wh[1]) > 900 { i.thumbnail(900, 900) } else { i }.to_rgba8();
                Preview::Picture(egui::ColorImage::from_rgba_unmultiplied([s.width() as usize, s.height() as usize], &s), wh)
            }
            Err(x) => Preview::Nothing(tr!("Cannot read the picture: {}", x)),
        };
    }
    match text::read(&e.path, 64 << 10) {
        Ok(Some((s, cut))) => Preview::Text(s, cut),
        Ok(None) => Preview::Nothing(tr!("No preview for this kind of file. Press Enter to open it.").into()),
        Err(x) => Preview::Nothing(ops::why(&x)),
    }
}

impl eframe::App for App {
    /// Inside a text box Ctrl+C/X/V mean text again; in the list they are left to `keys` and mean files.
    fn raw_input_hook(&mut self, ctx: &Context, raw: &mut egui::RawInput) {
        #[cfg(feature = "drive")]
        if let Some(d) = &mut self.drive {
            d.feed(ctx, raw);
        }
        if std::mem::take(&mut self.let_go) {
            raw.events.push(Event::PointerButton { pos: Pos2::ZERO, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
            raw.events.push(Event::PointerGone);
        }
        if !ctx.egui_wants_keyboard_input() {
            return;
        }
        for e in &mut raw.events {
            if let Event::Key { key, pressed: true, modifiers, .. } = e {
                if modifiers.command_only() {
                    match key {
                        Key::C => *e = Event::Copy,
                        Key::X => *e = Event::Cut,
                        Key::V => {
                            if let Some(s) = os::clip_text() {
                                *e = Event::Paste(s.replace("\r\n", "\n"));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(feature = "drive")]
        if self.drive.is_some() {
            ctx.request_repaint_after(Duration::from_millis(15));
        }
        self.receive();
        // Outside changes: wait for 250 quiet milliseconds before reading again, so unzipping or git checkout does not flicker
        let ripe: Vec<PathBuf> = self.dirty.iter().filter(|(_, t)| t.elapsed() > Duration::from_millis(250)).map(|(d, _)| d.clone()).collect();
        for d in ripe {
            self.dirty.remove(&d);
            for p in 0..self.set.layout.count() {
                if self.panes[p].tab().dir == d {
                    self.load(p);
                }
            }
        }
        if !self.dirty.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(260));
        }
        let focused = ctx.input(|i| i.focused);
        if focused && !self.was_focused {
            // Network drives send no change events, so read again when we get focus
            for p in 0..self.set.layout.count() {
                if fsx::is_network(&self.panes[p].tab().dir.clone()) {
                    self.load(p);
                }
            }
        }
        self.was_focused = focused;

        let mut cmds = Vec::new();
        self.keys(&ctx, &mut cmds);
        if let Some(e) = ctx.input(|i| if i.pointer.button_pressed(egui::PointerButton::Extra1) { Some(true) } else if i.pointer.button_pressed(egui::PointerButton::Extra2) { Some(false) } else { None }) {
            cmds.push(if e { Cmd::Back(self.active) } else { Cmd::Ahead(self.active) });
        }
        if self.home {
            side::places(self, ui, &mut cmds);
            egui::CentralPanel::default().frame(side::plain(ui)).show(ui, |ui| crate::home::show(self, ui, &mut cmds));
            // Clicking a folder on the left also leaves the home page
            if !cmds.is_empty() {
                self.home = false;
            }
        } else {
            self.look();
            side::toolbar(self, ui, &mut cmds);
            crate::home::hint_bar(self, ui);
            side::status(self, ui, &mut cmds);
            side::places(self, ui, &mut cmds);
            side::right(self, ui, &mut cmds);
            egui::CentralPanel::default().frame(side::plain(ui).inner_margin(4)).show(ui, |ui| self.grid(ui, &mut cmds));
        }
        self.dragging(&ctx, frame, &mut cmds);
        side::dialog(self, &ctx, &mut cmds);
        for c in cmds {
            self.apply(c, frame);
        }
        self.want_preview();
        // Repaint on a timer only while something runs; idle means fully idle
        let busy = !self.jobs.is_empty() || self.ai.busy.is_some() || (0..self.set.layout.count()).any(|p| self.panes[p].tab().loading);
        if busy {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        for j in &self.jobs {
            j.pr.stop();
        }
        self.save();
        // The AI is a separate process; wait until it is really gone, or it keeps running in the background
        if let Some((stop, _)) = self.ai.busy.take() {
            stop.store(true, Relaxed);
            let until = Instant::now() + Duration::from_secs(3);
            while Instant::now() < until && !matches!(self.rx.recv_timeout(Duration::from_millis(100)), Ok(Msg::Ai(..))) {}
        }
    }
}

impl App {
    fn grid(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Cmd>) {
        let r = ui.max_rect();
        let gap = 4.0;
        let (hw, hh) = ((r.width() - gap) / 2.0, (r.height() - gap) / 2.0);
        let at = |x: usize, y: usize, w: f32, h: f32| Rect::from_min_size(r.min + egui::vec2(x as f32 * (hw + gap), y as f32 * (hh + gap)), egui::vec2(w, h));
        let rects: Vec<Rect> = match self.set.layout {
            Layout::One => vec![r],
            Layout::Two => vec![at(0, 0, hw, r.height()), at(1, 0, hw, r.height())],
            Layout::Rows => vec![at(0, 0, r.width(), hh), at(0, 1, r.width(), hh)],
            Layout::Four => vec![at(0, 0, hw, hh), at(1, 0, hw, hh), at(0, 1, hw, hh), at(1, 1, hw, hh)],
        };
        if let Some(pos) = ui.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten()) {
            if let Some(p) = rects.iter().position(|r| r.contains(pos)) {
                if self.dialog.is_none() && !egui::Popup::is_any_open(ui.ctx()) {
                    self.active = p;
                }
            }
        }
        for (p, rect) in rects.into_iter().enumerate() {
            self.rects[p] = rect;
            let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("pane", p)).max_rect(rect));
            child.set_clip_rect(rect);
            self.pane(&mut child, p, rect, cmds);
        }
    }

    fn pane(&mut self, ui: &mut egui::Ui, p: usize, rect: Rect, cmds: &mut Vec<Cmd>) {
        let active = p == self.active;
        let v = ui.visuals();
        let line = if active && self.set.layout.count() > 1 { v.selection.stroke.color.gamma_multiply(0.55) } else { v.widgets.noninteractive.bg_stroke.color };
        ui.painter().rect(rect, 5, v.extreme_bg_color, egui::Stroke::new(1.0, line), egui::StrokeKind::Inside);
        let inner = rect.shrink(1.0);
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        ui.spacing_mut().item_spacing.y = 0.0;
        side::tabs(self, &mut ui, p, cmds);
        side::pathbar(self, &mut ui, p, cmds);
        let hidden = self.set.hidden;
        let two = self.set.layout.count() > 1;
        let dragging = self.drag.is_some();
        let t = self.panes[p].tab();
        // Search results arrive while searching
        if let View::Found { live, seen, .. } = &mut t.view {
            let fresh = {
                let l = live.lock().unwrap();
                let f = l[(*seen).min(l.len())..].to_vec();
                *seen = l.len();
                f
            };
            if !fresh.is_empty() {
                t.all.extend(fresh);
                t.arrange(hidden);
            }
        }
        match &mut t.view {
            View::Folder | View::Found { .. } => {
                let look = list::Look { pane: p, active, dragging, two, sizes: &self.sizes, cut: &self.cut };
                if let Some(d) = list::show(&mut ui, t, &look, hidden, cmds) {
                    self.drop_to = Some(d);
                }
                let sort = (t.sort, t.down);
                if matches!(t.view, View::Folder) && sort != self.set.sort && active {
                    self.set.sort = sort;
                }
            }
            View::Space(_) => views::space(&mut ui, t, p, cmds),
            View::Dup(_) => views::dup(&mut ui, t, p, cmds),
            View::Compare(_) => views::compare(&mut ui, t, p, cmds),
        }
    }
}

pub fn find_title(q: &scan::Query) -> String {
    let mut s = q.name.trim().to_string();
    if let Some(a) = q.after {
        s = format!("{s} ≥ {}", when::date(a));
    }
    if s.trim().is_empty() { tr!("Search").into() } else { tr!("Found: {}", s.trim()) }
}
