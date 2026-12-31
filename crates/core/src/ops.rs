//! Everything that changes the disk enters through `run`. Each finished step is written to a journal, so it can be undone even after a crash.
use crate::tr;
use crate::{fsx, recycle, when, Progress};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Clash {
    /// Skip when the destination has the same name
    Skip,
    /// Keep both, the new one gets (2)
    Both,
    /// Recycle the old one, then put the new one in place
    Replace,
}

#[derive(Clone, Debug)]
pub enum Job {
    Copy { from: Vec<PathBuf>, to: PathBuf, clash: Clash },
    Move { from: Vec<PathBuf>, to: PathBuf, clash: Clash },
    Recycle(Vec<PathBuf>),
    Rename(Vec<(PathBuf, String)>),
    NewDir(PathBuf),
    NewFile(PathBuf),
    /// An AI plan: steps already checked and agreed to by a person
    Plan { label: String, steps: Vec<crate::ai::Step> },
    Undo(PathBuf),
}

impl Job {
    pub fn label(&self) -> String {
        match self {
            Job::Copy { from, .. } => tr!("Copy {} items", from.len()),
            Job::Move { from, .. } => tr!("Move {} items", from.len()),
            Job::Recycle(v) => tr!("Delete {} items", v.len()),
            Job::Rename(v) => tr!("Rename {} items", v.len()),
            Job::NewDir(_) => tr!("Create folder").into(),
            Job::NewFile(_) => tr!("Create file").into(),
            Job::Plan { label, .. } => label.clone(),
            Job::Undo(_) => tr!("Undo").into(),
        }
    }
}

#[derive(Default, Debug)]
pub struct Report {
    pub label: String,
    pub done: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
    pub notes: Vec<String>,
    /// Newly appeared items, for the interface to select
    pub made: Vec<PathBuf>,
    /// The record used for undo
    pub journal: PathBuf,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
enum Did {
    Moved { from: PathBuf, to: PathBuf },
    MadeDir { at: PathBuf },
    Made { at: PathBuf, size: u64, modified: i64 },
    Binned { from: PathBuf, now: PathBuf },
}

/// The journal of one action: a title on the first line, then one step per line.
struct Journal {
    path: PathBuf,
    file: Option<fs::File>,
    label: String,
}

static SEQ: AtomicU32 = AtomicU32::new(0);

fn journal_dir() -> PathBuf {
    crate::data_dir().join("journal")
}

impl Journal {
    fn new(label: &str) -> Journal {
        let name = format!("{}-{:05}-{:04}.jsonl", when::stamp(), std::process::id(), SEQ.fetch_add(1, Relaxed));
        Journal { path: journal_dir().join(name), file: None, label: label.into() }
    }
    /// Make sure the journal can be written before starting; if it cannot, touch nothing.
    fn open(&mut self) -> io::Result<()> {
        fs::create_dir_all(journal_dir())?;
        let mut f = fs::OpenOptions::new().create_new(true).append(true).open(&self.path)?;
        writeln!(f, "{}", serde_json::to_string(&self.label)?)?;
        self.file = Some(f);
        Ok(())
    }
    fn add(&mut self, d: Did) {
        if let (Some(f), Ok(line)) = (self.file.as_mut(), serde_json::to_string(&d)) {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Actions that can be undone, newest first: (journal, label, time).
pub fn history(max: usize) -> Vec<(PathBuf, String, i64)> {
    let mut files: Vec<PathBuf> = fs::read_dir(journal_dir())
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "jsonl")).collect())
        .unwrap_or_default();
    files.sort();
    files.reverse();
    files
        .into_iter()
        .filter_map(|p| {
            let text = fs::read_to_string(&p).ok()?;
            let mut lines = text.lines();
            let label: String = serde_json::from_str(lines.next()?).ok()?;
            lines.next()?; // Nothing succeeded, so there is nothing to undo
            let at = fs::metadata(&p).ok()?.modified().map(when::secs).unwrap_or(0);
            Some((p, label, at))
        })
        .take(max)
        .collect()
}

pub fn run(job: Job, pr: &Progress) -> Report {
    let mut j = Journal::new(&job.label());
    let mut r = Report { label: job.label(), ..Default::default() };
    if !matches!(job, Job::Undo(_)) {
        if let Err(e) = j.open() {
            r.errors.push(tr!("The undo record could not be written, so no file was touched: {}", e));
            return r;
        }
    }
    match job {
        Job::Copy { from, to, clash } => transfer(&from, &to, clash, false, pr, &mut j, &mut r),
        Job::Move { from, to, clash } => transfer(&from, &to, clash, true, pr, &mut j, &mut r),
        Job::Recycle(v) => bin(&v, pr, &mut j, &mut r),
        Job::Rename(v) => rename_all(&v, &mut j, &mut r),
        Job::NewDir(p) => make(&p, true, &mut j, &mut r),
        Job::NewFile(p) => make(&p, false, &mut j, &mut r),
        Job::Plan { steps, .. } => plan(steps, pr, &mut j, &mut r),
        Job::Undo(p) => undo(&p, pr, &mut r),
    }
    if pr.cancelled() {
        r.notes.push(tr!("Stopped. What was already done can be undone.").into());
    }
    r.journal = j.path.clone();
    drop(j.file.take());
    if fs::read_to_string(&j.path).is_ok_and(|t| t.lines().count() < 2) {
        let _ = fs::remove_file(&j.path);
    }
    r
}

fn make(p: &Path, dir: bool, j: &mut Journal, r: &mut Report) {
    let name = p.file_name().unwrap_or_default().to_string_lossy();
    let made = fsx::check_name(&name).and_then(|_| {
        if dir { fs::create_dir(p) } else { fs::File::create_new(p).map(|_| ()) }.map_err(|e| why(&e))
    });
    match made {
        Ok(()) => {
            j.add(if dir { Did::MadeDir { at: p.into() } } else { mark(p) });
            r.done += 1;
            r.made.push(p.into());
        }
        Err(e) => r.errors.push(tr!("{0}: {1}", name, e)),
    }
}

fn mark(p: &Path) -> Did {
    let m = fs::symlink_metadata(p).ok();
    Did::Made {
        at: p.into(),
        size: m.as_ref().filter(|m| m.is_file()).map(|m| m.len()).unwrap_or(0),
        modified: m.and_then(|m| m.modified().ok()).map(when::secs).unwrap_or(0),
    }
}

/// Say system errors in plain words.
pub fn why(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::AlreadyExists => tr!("The same name already exists").into(),
        io::ErrorKind::NotFound => tr!("Not found; it may have been moved").into(),
        io::ErrorKind::PermissionDenied => tr!("No permission, or another program is using it").into(),
        io::ErrorKind::StorageFull => tr!("Not enough disk space").into(),
        io::ErrorKind::Interrupted => tr!("Stopped").into(),
        _ => match e.raw_os_error() {
            Some(32) if cfg!(windows) => tr!("Another program is using it").into(),
            Some(1235) if cfg!(windows) => tr!("Stopped").into(),
            _ => e.to_string(),
        },
    }
}

fn bin(items: &[PathBuf], pr: &Progress, j: &mut Journal, r: &mut Report) {
    pr.files_total.fetch_add(items.len() as u64, Relaxed);
    let mut shelf = None;
    // Send in batches so there is a chance to stop
    for part in items.chunks(50) {
        if pr.cancelled() {
            break;
        }
        pr.at(&part[0]);
        recycle::recycle(part, &mut |res| {
            pr.files.fetch_add(1, Relaxed);
            match res {
                Ok(g) => {
                    if g.shelved {
                        shelf = g.now.parent().map(Path::to_path_buf);
                    }
                    j.add(Did::Binned { from: g.from, now: g.now });
                    r.done += 1;
                }
                Err((p, e)) => r.errors.push(tr!("{0}: {1}", p.display(), e)),
            }
        });
    }
    if let Some(s) = shelf {
        r.notes.push(tr!("What did not fit in the recycle bin was put in {}", s.display()));
    }
}

struct Ctx<'a> {
    clash: Clash,
    sync: bool,
    pr: &'a Progress,
    j: &'a mut Journal,
    r: &'a mut Report,
}

fn transfer(from: &[PathBuf], to: &Path, clash: Clash, moving: bool, pr: &Progress, j: &mut Journal, r: &mut Report) {
    if !to.is_dir() {
        r.errors.push(tr!("{}: the destination is not a folder", to.display()));
        return;
    }
    let mut todo = Vec::new();
    for src in from {
        let is_dir = src.is_dir() && !src.is_symlink();
        if src.file_name().is_none() {
            r.errors.push(tr!("{}: a whole drive cannot be moved", src.display()));
        } else if is_dir && fsx::inside(to, src) {
            r.errors.push(tr!("{}: cannot go inside itself", src.display()));
        } else if moving && src.parent().is_some_and(|p| fsx::inside(p, to) && fsx::inside(to, p)) {
            r.skipped += 1; // Already here
        } else {
            todo.push(src);
        }
    }
    let mut cx = Ctx { clash, sync: moving, pr, j, r };
    let mut slow = Vec::new();
    for src in todo {
        if pr.cancelled() {
            return;
        }
        let dst = to.join(src.file_name().unwrap_or_default());
        if moving {
            pr.at(src);
            match quick_move(src, &dst, &mut cx) {
                Some(()) => {}
                None => slow.push((src, dst)),
            }
        } else {
            slow.push((src, dst));
        }
    }
    // Contents really have to be moved: add up the total first so the progress bar means something
    for (src, _) in &slow {
        measure(src, pr);
    }
    if let (Some((_, free)), need) = (fsx::free_space(to), pr.bytes_total.load(Relaxed)) {
        if !slow.is_empty() && need > free {
            cx.r.errors.push(tr!("Not enough space: {0} needed, {1} free. Nothing was started.", crate::human(need), crate::human(free)));
            return;
        }
    }
    for (src, dst) in slow {
        if pr.cancelled() {
            return;
        }
        let same_place = src.parent().is_some_and(|p| fsx::inside(p, to) && fsx::inside(to, p));
        let keep = cx.clash;
        if same_place {
            cx.clash = Clash::Both; // Copying in place means the user wants a duplicate
        }
        let whole = copy_node(src, &dst, true, &mut cx);
        cx.clash = keep;
        if !moving {
            continue;
        }
        if !whole {
            cx.r.notes.push(tr!("“{}” was not copied completely, so the original stays", src.file_name().unwrap_or_default().to_string_lossy()));
            continue;
        }
        let mut binned = false;
        recycle::recycle(std::slice::from_ref(src), &mut |res| match res {
            Ok(g) => {
                binned = !g.shelved;
                cx.j.add(Did::Binned { from: g.from, now: g.now });
            }
            Err((p, e)) => cx.r.errors.push(tr!("Copied, but the original {0} was not removed: {1}", p.display(), e)),
        });
        let note = tr!("Moved to another drive: the originals are in the recycle bin, and space is freed once it is emptied");
        if binned && !cx.r.notes.iter().any(|n| n == note) {
            cx.r.notes.push(note.into());
        }
    }
}

/// On the same drive a rename is enough. None means the contents really have to move (another drive, or two folders to merge).
fn quick_move(src: &Path, dst: &Path, cx: &mut Ctx) -> Option<()> {
    let mut dst = dst.to_path_buf();
    if fsx::exists(&dst) {
        match cx.clash {
            Clash::Skip => {
                cx.r.skipped += 1;
                return Some(());
            }
            Clash::Both => dst = fsx::free_name(&dst),
            Clash::Replace => {
                if src.is_dir() && dst.is_dir() {
                    return None;
                }
                if !clear_way(&dst, cx) {
                    return Some(());
                }
            }
        }
    }
    match fsx::rename_new(src, &dst) {
        Ok(()) => {
            cx.j.add(Did::Moved { from: src.into(), to: dst.clone() });
            cx.r.done += 1;
            cx.r.made.push(dst);
            Some(())
        }
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices || e.raw_os_error() == Some(17) && cfg!(windows) => None,
        Err(e) => {
            cx.r.errors.push(tr!("{0}: {1}", src.display(), why(&e)));
            Some(())
        }
    }
}

fn clear_way(dst: &Path, cx: &mut Ctx) -> bool {
    let mut ok = false;
    recycle::recycle(&[dst.to_path_buf()], &mut |res| match res {
        Ok(g) => {
            ok = true;
            cx.j.add(Did::Binned { from: g.from, now: g.now });
        }
        Err((p, e)) => cx.r.errors.push(tr!("{0}: the old one could not be moved away, {1}", p.display(), e)),
    });
    ok
}

fn measure(p: &Path, pr: &Progress) {
    let Ok(m) = fs::symlink_metadata(p) else { return };
    if m.is_file() {
        pr.files_total.fetch_add(1, Relaxed);
        pr.bytes_total.fetch_add(m.len(), Relaxed);
    } else if m.is_dir() {
        for e in fs::read_dir(p).into_iter().flatten().flatten() {
            if pr.cancelled() {
                return;
            }
            measure(&e.path(), pr);
        }
    }
}

/// Returns "everything was copied". If anything failed, a move must leave the source alone.
fn copy_node(src: &Path, dst: &Path, note: bool, cx: &mut Ctx) -> bool {
    if cx.pr.cancelled() {
        return false;
    }
    let name = src.display().to_string();
    let m = match fs::symlink_metadata(src) {
        Ok(m) => m,
        Err(e) => {
            cx.r.errors.push(tr!("{0}: {1}", name, why(&e)));
            return false;
        }
    };
    if m.file_type().is_symlink() {
        cx.r.errors.push(tr!("{}: is a link (junction or symlink) and was not copied", name));
        return false;
    }
    let mut dst = dst.to_path_buf();
    if !m.is_dir() {
        return copy_file(src, &mut dst, m.len(), note, cx);
    }
    let mut fresh = true;
    if fsx::exists(&dst) {
        if cx.clash == Clash::Both && note {
            dst = fsx::free_name(&dst);
        } else if dst.is_dir() && !dst.is_symlink() {
            fresh = false; // Merge
        } else {
            cx.r.skipped += 1;
            cx.r.errors.push(tr!("{}: something with the same name is not a folder, skipped", dst.display()));
            return false;
        }
    }
    if fresh {
        if let Err(e) = fs::create_dir(&dst) {
            cx.r.errors.push(tr!("{0}: {1}", dst.display(), why(&e)));
            return false;
        }
        // Record it first, so it can be taken back even if we stop halfway
        if note {
            cx.j.add(mark(&dst));
            cx.r.made.push(dst.clone());
        }
    }
    let kids = match fs::read_dir(src) {
        Ok(k) => k,
        Err(e) => {
            cx.r.errors.push(tr!("{0}: {1}", name, why(&e)));
            return false;
        }
    };
    let mut whole = true;
    for k in kids {
        whole &= match k {
            // One record is enough for a new folder; only merging into an existing one is recorded per file
            Ok(k) => copy_node(&k.path(), &dst.join(k.file_name()), note && !fresh, cx),
            Err(_) => false,
        };
    }
    if let (true, Ok(t)) = (fresh, m.modified()) {
        let _ = keep_dir_time(&dst, t);
    }
    if note && fresh {
        cx.r.done += 1;
    }
    whole
}

fn keep_dir_time(dir: &Path, t: std::time::SystemTime) -> io::Result<()> {
    #[cfg(windows)]
    let f = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000).open(dir)?
    };
    #[cfg(not(windows))]
    let f = fs::File::open(dir)?;
    f.set_modified(t)
}

fn copy_file(src: &Path, dst: &mut PathBuf, len: u64, note: bool, cx: &mut Ctx) -> bool {
    cx.pr.at(src);
    let base = cx.pr.bytes.load(Relaxed);
    let finish = |cx: &Ctx| {
        cx.pr.bytes.store(base + len, Relaxed);
        cx.pr.files.fetch_add(1, Relaxed);
    };
    let mut old = None;
    if fsx::exists(dst) {
        match cx.clash {
            Clash::Skip => {
                cx.r.skipped += 1;
                finish(cx);
                return false;
            }
            Clash::Both => *dst = fsx::free_name(dst),
            Clash::Replace => old = Some(dst.clone()),
        }
    }
    // Write under a temporary name and swap in the real one when complete, so an interruption never leaves a broken file that looks fine
    let part = fsx::free_name(&fsx::with_suffix(dst, ".jfiles-part"));
    let pr = cx.pr;
    let r = fsx::copy_data(src, &part, &mut |done| {
        pr.bytes.store(base + done, Relaxed);
        !pr.cancelled()
    })
    .and_then(|_| {
        if fs::metadata(&part)?.len() != fs::metadata(src)?.len() {
            return Err(io::Error::other(tr!("The size does not match after copying")));
        }
        if cx.sync {
            fs::OpenOptions::new().write(true).open(&part).and_then(|f| f.sync_all()).or_else(|e| {
                // Read-only files cannot be opened for writing; that is not a failure
                if e.kind() == io::ErrorKind::PermissionDenied { Ok(()) } else { Err(e) }
            })?;
        }
        Ok(())
    });
    let r = match r {
        Ok(()) => {
            // Only move the old one away once the new one is complete
            if old.as_deref().is_some_and(|o| !clear_way(o, cx)) {
                let _ = fs::remove_file(&part);
                return false;
            }
            fsx::rename_new(&part, dst)
        }
        e => e,
    };
    finish(cx);
    match r {
        Ok(()) => {
            if note {
                cx.j.add(mark(dst));
                cx.r.done += 1;
                cx.r.made.push(dst.clone());
            }
            true
        }
        Err(e) => {
            let _ = fs::remove_file(&part);
            if !cx.pr.cancelled() {
                cx.r.errors.push(tr!("{0}: {1}", src.display(), why(&e)));
            }
            false
        }
    }
}

/// Batch rename. When names swap (A→B, B→A), first give all of them temporary names, then the final ones.
fn rename_all(pairs: &[(PathBuf, String)], j: &mut Journal, r: &mut Report) {
    let key = |p: &Path| p.to_string_lossy().to_lowercase();
    let sources: std::collections::HashSet<String> = pairs.iter().map(|(p, _)| key(p)).collect();
    let mut two_step = Vec::new();
    let one = |from: &Path, to: &Path, j: &mut Journal, r: &mut Report| match fsx::rename_new(from, to) {
        Ok(()) => {
            j.add(Did::Moved { from: from.into(), to: to.into() });
            true
        }
        Err(e) => {
            r.errors.push(tr!("{0}: {1}", from.display(), why(&e)));
            false
        }
    };
    for (from, name) in pairs {
        if let Err(e) = fsx::check_name(name) {
            r.errors.push(tr!("{0}: {1}", name, e));
            continue;
        }
        let to = from.with_file_name(name);
        if &to == from {
            r.skipped += 1;
        } else if key(&to) != key(from) && sources.contains(&key(&to)) {
            let mid = fsx::free_name(&fsx::with_suffix(from, ".jfiles-tmp"));
            if one(from, &mid, j, r) {
                two_step.push((from.clone(), mid, to));
            }
        } else if one(from, &to, j, r) {
            r.done += 1;
            r.made.push(to);
        }
    }
    for (from, mid, to) in two_step {
        if one(&mid, &to, j, r) {
            r.done += 1;
            r.made.push(to);
        } else {
            one(&mid, &from, j, r);
        }
    }
}

fn plan(steps: Vec<crate::ai::Step>, pr: &Progress, j: &mut Journal, r: &mut Report) {
    use crate::ai::Act;
    pr.files_total.store(steps.len() as u64, Relaxed);
    for s in steps {
        if pr.cancelled() {
            break;
        }
        pr.files.fetch_add(1, Relaxed);
        // If the file changed since the AI saw the list, this step is void
        if let Some(e) = &s.item {
            let same = fsx::Entry::read(&e.path).is_ok_and(|n| n.size == e.size && n.modified == e.modified && n.is_dir == e.is_dir);
            if !same {
                r.errors.push(tr!("{}: changed since you looked, skipped", e.name));
                continue;
            }
        }
        match (s.act, s.item) {
            (Act::Mkdir(d), _) => mkdirs(&d, j, r),
            (Act::Move(to), Some(e)) => {
                if let Some(dir) = to.parent() {
                    mkdirs(dir, j, r);
                }
                match fsx::rename_new(&e.path, &to) {
                    Ok(()) => {
                        j.add(Did::Moved { from: e.path, to: to.clone() });
                        r.done += 1;
                        r.made.push(to);
                    }
                    Err(x) => r.errors.push(tr!("{0}: {1}", e.name, why(&x))),
                }
            }
            (Act::Trash, Some(e)) => recycle::recycle(&[e.path], &mut |res| match res {
                Ok(g) => {
                    j.add(Did::Binned { from: g.from, now: g.now });
                    r.done += 1;
                }
                Err((p, x)) => r.errors.push(tr!("{0}: {1}", p.display(), x)),
            }),
            _ => {}
        }
    }
}

/// Create level by level and record each one, so undo knows which were ours.
fn mkdirs(dir: &Path, j: &mut Journal, r: &mut Report) {
    if dir.is_dir() {
        return;
    }
    if let Some(up) = dir.parent() {
        mkdirs(up, j, r);
    }
    match fs::create_dir(dir) {
        Ok(()) => j.add(Did::MadeDir { at: dir.into() }),
        Err(e) => r.errors.push(tr!("{0}: {1}", dir.display(), why(&e))),
    }
}

fn undo(journal: &Path, pr: &Progress, r: &mut Report) {
    let Ok(text) = fs::read_to_string(journal) else {
        r.errors.push(tr!("The undo record was not found").into());
        return;
    };
    let mut lines = text.lines();
    if let Some(label) = lines.next().and_then(|l| serde_json::from_str::<String>(l).ok()) {
        r.label = tr!("Undo “{}”", label);
    }
    let dids: Vec<Did> = lines.filter_map(|l| serde_json::from_str(l).ok()).collect();
    pr.files_total.store(dids.len() as u64, Relaxed);
    let mut left = Vec::new();
    for d in dids.into_iter().rev() {
        pr.files.fetch_add(1, Relaxed);
        let res = if pr.cancelled() { Err(tr!("Stopped").to_string()) } else { undo_one(&d, r) };
        match res {
            Ok(()) => r.done += 1,
            Err(e) => {
                r.errors.push(e);
                left.push(d);
            }
        }
    }
    // What could not be undone stays in the record, to try again after the cause is fixed
    let done = journal.with_extension("done");
    if left.is_empty() {
        let _ = fs::rename(journal, done);
    } else {
        left.reverse();
        let mut out = text.lines().next().unwrap_or("\"\"").to_string() + "\n";
        for d in &left {
            out += &(serde_json::to_string(d).unwrap_or_default() + "\n");
        }
        let _ = fs::write(journal, out);
    }
}

fn undo_one(d: &Did, r: &mut Report) -> Result<(), String> {
    match d {
        Did::Moved { from, to } => {
            if !fsx::exists(to) {
                return Err(tr!("{}: no longer there, cannot be moved back", to.display()));
            }
            fsx::rename_new(to, from).map_err(|e| tr!("{0}: {1}", from.display(), why(&e)))?;
            r.made.push(from.clone());
            Ok(())
        }
        // Only remove empty folders; if something was put in later, leave them
        Did::MadeDir { at } => match fs::remove_dir(at) {
            Ok(()) => Ok(()),
            Err(_) if !fsx::exists(at) => Ok(()),
            Err(_) => {
                r.notes.push(tr!("“{}” still has things in it, so it stays", at.display()));
                Ok(())
            }
        },
        Did::Made { at, size, modified } => {
            let Ok(e) = fsx::Entry::read(at) else { return Ok(()) };
            if !e.is_dir && (e.size != *size || e.modified != *modified) {
                return Err(tr!("{}: changed after it was copied, so it stays", at.display()));
            }
            let mut out = Ok(());
            recycle::recycle(&[at.clone()], &mut |res| {
                if let Err((p, e)) = res {
                    out = Err(tr!("{0}: {1}", p.display(), e));
                }
            });
            out
        }
        Did::Binned { from, now } => {
            recycle::restore(from, now)?;
            r.made.push(from.clone());
            Ok(())
        }
    }
}
