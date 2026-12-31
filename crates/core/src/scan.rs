//! Walks folders in parallel. Space, search, duplicates and compare all share this one, so the rule is written once: never follow a link.
use crate::{fsx, fsx::Entry, Progress};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Condvar, Mutex};

pub trait Visit: Send {
    /// Called when a folder has been listed. Remove from `down` the subfolders you do not want to enter.
    fn dir(&mut self, id: u32, parent: u32, path: &Path, entries: &[Entry], down: &mut dyn FnMut(&Entry) -> u32);
}

struct Queue {
    todo: Vec<(PathBuf, u32, u32)>,
    busy: usize,
}

pub fn threads(root: &Path) -> usize {
    let cpu = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    if fsx::is_network(root) { 4 } else { cpu.clamp(2, 8) }
}

/// One `V` per thread, handed back together at the end, so no locks on the way. Returns how many folders could not be read.
pub fn walk<V: Visit>(root: &Path, pr: &Progress, make: impl Fn() -> V + Sync) -> (Vec<V>, u64) {
    let q = Mutex::new(Queue { todo: vec![(root.to_path_buf(), 0, 0)], busy: 0 });
    let bell = Condvar::new();
    let ids = AtomicU32::new(1);
    let denied = AtomicU32::new(0);
    let work = || {
        let mut v = make();
        let mut next = Vec::new();
        loop {
            let (path, id, parent) = {
                let mut g = q.lock().unwrap();
                loop {
                    if pr.cancelled() {
                        g.todo.clear();
                    }
                    if let Some(t) = g.todo.pop() {
                        g.busy += 1;
                        break t;
                    }
                    if g.busy == 0 {
                        bell.notify_all();
                        return v;
                    }
                    g = bell.wait(g).unwrap();
                }
            };
            match fsx::list(&path) {
                Ok(entries) => {
                    pr.files.fetch_add(entries.len() as u64, Relaxed);
                    pr.bytes.fetch_add(entries.iter().map(|e| e.size).sum(), Relaxed);
                    if id % 64 == 0 {
                        pr.at(&path);
                    }
                    v.dir(id, parent, &path, &entries, &mut |e| {
                        if !e.is_dir || e.is_link {
                            return 0;
                        }
                        let n = ids.fetch_add(1, Relaxed);
                        next.push((e.path.clone(), n, id));
                        n
                    });
                }
                Err(_) => {
                    denied.fetch_add(1, Relaxed);
                }
            }
            let mut g = q.lock().unwrap();
            g.busy -= 1;
            let more = next.len();
            g.todo.append(&mut next);
            let finished = g.busy == 0 && g.todo.is_empty();
            drop(g);
            if more > 1 || finished {
                bell.notify_all();
            } else if more == 1 {
                bell.notify_one();
            }
        }
    };
    let out = std::thread::scope(|s| {
        let hs: Vec<_> = (0..threads(root)).map(|_| s.spawn(work)).collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    (out, denied.load(Relaxed) as u64)
}

// ---------- space ----------

pub struct Dir {
    pub name: Box<str>,
    pub parent: u32,
    pub size: u64,
    pub files: u64,
}

pub struct Space {
    pub root: PathBuf,
    /// The id is the position; 0 is the root.
    pub dirs: Vec<Dir>,
    pub kids: HashMap<u32, Vec<u32>>,
    pub big: Vec<Entry>,
    /// Things that can be regenerated: (folder id, rule)
    pub junk: Vec<(u32, &'static crate::clean::Rule)>,
    /// Space per extension: (extension, size, files), largest first
    pub kinds: Vec<(Box<str>, u64, u64)>,
    pub denied: u64,
}

const BIG: usize = 500;

struct SpaceV {
    dirs: Vec<(u32, Dir)>,
    big: BinaryHeap<Reverse<(u64, PathBuf)>>,
    junk: Vec<(u32, &'static crate::clean::Rule)>,
    kinds: HashMap<String, (u64, u64)>,
}

impl Visit for SpaceV {
    fn dir(&mut self, id: u32, _: u32, path: &Path, entries: &[Entry], down: &mut dyn FnMut(&Entry) -> u32) {
        let (mut size, mut files) = (0, 0);
        for e in entries {
            if e.is_dir {
                let n = down(e);
                if n != 0 {
                    self.dirs.push((n, Dir { name: e.name.as_str().into(), parent: id, size: 0, files: 0 }));
                    if let Some(r) = crate::clean::rule(e, path, entries) {
                        self.junk.push((n, r));
                    }
                }
                continue;
            }
            // Cloud-only files take no space on this computer
            let real = if e.cloud { 0 } else { e.size };
            size += real;
            files += 1;
            let k = self.kinds.entry(e.ext()).or_default();
            *k = (k.0 + real, k.1 + 1);
            if real > 1 << 20 && (self.big.len() < BIG || self.big.peek().is_some_and(|m| m.0 .0 < real)) {
                self.big.push(Reverse((real, e.path.clone())));
                if self.big.len() > BIG {
                    self.big.pop();
                }
            }
        }
        // Own files are first counted in an unnamed entry and merged at the end
        self.dirs.push((id, Dir { name: "".into(), parent: u32::MAX, size, files }));
    }
}

pub fn space(root: &Path, pr: &Progress) -> Space {
    let (parts, denied) = walk(root, pr, || SpaceV { dirs: vec![], big: BinaryHeap::new(), junk: vec![], kinds: HashMap::new() });
    let max = parts.iter().flat_map(|p| p.dirs.iter().map(|d| d.0)).max().unwrap_or(0) as usize;
    let mut dirs: Vec<Dir> = (0..=max).map(|_| Dir { name: "".into(), parent: 0, size: 0, files: 0 }).collect();
    let mut big = Vec::new();
    let mut junk = Vec::new();
    let mut kinds: HashMap<String, (u64, u64)> = HashMap::new();
    for p in parts {
        for (k, (s, n)) in p.kinds {
            let o = kinds.entry(k).or_default();
            *o = (o.0 + s, o.1 + n);
        }
        for (id, d) in p.dirs {
            let slot = &mut dirs[id as usize];
            if d.parent == u32::MAX {
                slot.size = d.size;
                slot.files = d.files;
            } else {
                slot.name = d.name;
                slot.parent = d.parent;
            }
        }
        big.extend(p.big.into_iter().map(|r| r.0));
        junk.extend(p.junk);
    }
    // A subfolder's id is always larger than its parent's, so adding backwards gives the totals
    let mut kids: HashMap<u32, Vec<u32>> = HashMap::new();
    for i in (1..dirs.len()).rev() {
        let (p, s, f) = (dirs[i].parent as usize, dirs[i].size, dirs[i].files);
        dirs[p].size += s;
        dirs[p].files += f;
        kids.entry(p as u32).or_default().push(i as u32);
    }
    for v in kids.values_mut() {
        v.sort_by_key(|i| Reverse(dirs[*i as usize].size));
    }
    big.sort_by(|a, b| b.0.cmp(&a.0));
    big.truncate(BIG);
    // Inside something that can be regenerated there may be more; keep only the outermost
    let marked: std::collections::HashSet<u32> = junk.iter().map(|j| j.0).collect();
    junk.retain(|(id, _)| {
        let mut up = *id;
        while up != 0 {
            up = dirs[up as usize].parent;
            if marked.contains(&up) {
                return false;
            }
        }
        true
    });
    junk.sort_by_key(|(id, _)| Reverse(dirs[*id as usize].size));
    let big = big.into_iter().filter_map(|(_, p)| Entry::read(&p).ok()).collect();
    let mut kinds: Vec<_> = kinds.into_iter().map(|(k, (s, n))| (k.into(), s, n)).collect();
    kinds.sort_by(|a: &(Box<str>, u64, u64), b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Space { root: root.into(), dirs, kids, big, junk, kinds, denied }
}

impl Space {
    pub fn path(&self, mut id: u32) -> PathBuf {
        let mut names = Vec::new();
        while id != 0 {
            names.push(&*self.dirs[id as usize].name);
            id = self.dirs[id as usize].parent;
        }
        let mut p = self.root.clone();
        p.extend(names.iter().rev());
        p
    }
    /// After deleting or moving, update the numbers without scanning again.
    pub fn remove(&mut self, id: u32) {
        let (s, f, p) = {
            let d = &self.dirs[id as usize];
            (d.size, d.files, d.parent)
        };
        if let Some(k) = self.kids.get_mut(&p) {
            k.retain(|x| *x != id);
        }
        self.junk.retain(|j| j.0 != id);
        self.shrink(p, s, f);
    }
    /// The folder id of a path; none when it is not in the tree (a file, for example).
    pub fn find(&self, path: &Path) -> Option<u32> {
        let mut at = 0;
        for c in path.strip_prefix(&self.root).ok()?.components() {
            let name = c.as_os_str().to_string_lossy();
            at = *self.kids.get(&at)?.iter().find(|k| *self.dirs[**k as usize].name == *name)?;
        }
        Some(at)
    }
    /// Subtract from this folder all the way up.
    pub fn shrink(&mut self, dir: u32, s: u64, f: u64) {
        let mut up = dir;
        loop {
            let d = &mut self.dirs[up as usize];
            d.size = d.size.saturating_sub(s);
            d.files = d.files.saturating_sub(f);
            if up == 0 {
                break;
            }
            up = d.parent;
        }
    }
}

// ---------- search ----------

#[derive(Clone, Default, Debug, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Query {
    /// All words separated by spaces must appear; with * or ? the whole name must match
    pub name: String,
    /// Extensions separated by commas
    pub ext: String,
    pub min: Option<u64>,
    pub max: Option<u64>,
    pub after: Option<i64>,
    pub before: Option<i64>,
    pub dirs: bool,
    /// Also look inside .git, node_modules and the like
    pub deep: bool,
}

pub struct Matcher {
    words: Vec<String>,
    glob: bool,
    exts: Vec<String>,
    q: Query,
}

impl Matcher {
    pub fn new(q: &Query) -> Matcher {
        let name = q.name.trim().to_lowercase();
        let glob = name.contains(['*', '?']);
        Matcher {
            words: if glob { vec![name] } else { name.split_whitespace().map(Into::into).collect() },
            glob,
            exts: q.ext.to_lowercase().split([',', ' ', '、']).map(|s| s.trim_start_matches(['*', '.']).to_string()).filter(|s| !s.is_empty()).collect(),
            q: q.clone(),
        }
    }
    pub fn hit(&self, e: &Entry) -> bool {
        let q = &self.q;
        if e.is_dir && (!q.dirs || q.min.is_some() || q.max.is_some() || !self.exts.is_empty()) {
            return false;
        }
        if q.min.is_some_and(|m| e.size < m) || q.max.is_some_and(|m| e.size > m) {
            return false;
        }
        if q.after.is_some_and(|t| e.modified < t) || q.before.is_some_and(|t| e.modified > t) {
            return false;
        }
        if !self.exts.is_empty() && !self.exts.contains(&e.ext()) {
            return false;
        }
        if self.words.is_empty() {
            return true;
        }
        let name = e.name.to_lowercase();
        if self.glob { glob(&self.words[0], &name) } else { self.words.iter().all(|w| name.contains(w.as_str())) }
    }
}

pub fn glob(pat: &str, s: &str) -> bool {
    let (p, s): (Vec<char>, Vec<char>) = (pat.chars().collect(), s.chars().collect());
    let (mut i, mut j, mut star, mut back) = (0, 0, None, 0);
    while j < s.len() {
        if i < p.len() && p[i] == '*' {
            star = Some(i);
            back = j;
            i += 1;
        } else if i < p.len() && (p[i] == '?' || p[i] == s[j]) {
            i += 1;
            j += 1;
        } else if let Some(k) = star {
            i = k + 1;
            back += 1;
            j = back;
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

/// Hand over results as they are found and stop at the limit, so the interface need not wait for the whole walk.
pub fn find(root: &Path, q: &Query, pr: &Progress, out: &Mutex<Vec<Entry>>, limit: usize) -> u64 {
    struct V<'a>(&'a Matcher, bool, &'a Mutex<Vec<Entry>>, &'a Progress, usize);
    impl Visit for V<'_> {
        fn dir(&mut self, _: u32, _: u32, _: &Path, es: &[Entry], down: &mut dyn FnMut(&Entry) -> u32) {
            let mut hits: Vec<Entry> = Vec::new();
            for e in es {
                if e.is_dir && (self.1 || !crate::clean::noise(&e.name)) {
                    down(e);
                }
                if self.0.hit(e) {
                    hits.push(e.clone());
                }
            }
            if !hits.is_empty() {
                let mut o = self.2.lock().unwrap();
                o.append(&mut hits);
                if o.len() >= self.4 {
                    o.truncate(self.4);
                    self.3.stop();
                }
            }
        }
    }
    let m = Matcher::new(q);
    walk(root, pr, || V(&m, q.deep, out, pr, limit)).1
}
