//! One tab: a folder, search results, or the result of a space, duplicate or compare run.
use jfiles_core::tr;
use jfiles_core::{compare, dup, fsx::Entry, scan, Progress};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Sort {
    Name,
    Size,
    Time,
    Kind,
}

pub enum View {
    Folder,
    /// Search, recent, large files: items come from different folders, so show where they are
    Found { title: String, live: Arc<Mutex<Vec<Entry>>>, seen: usize },
    Space(Box<SpaceView>),
    Dup(Vec<dup::Group>),
    Compare(CompareView),
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Tree,
    Kinds,
    Junk,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Row {
    Dir { id: u32, depth: u16 },
    File { dir: u32, at: u32, depth: u16 },
}

#[derive(Default)]
pub struct SpaceView {
    pub space: Option<scan::Space>,
    pub mode: Mode,
    pub open: HashSet<u32>,
    /// Only opened folders list their files, so not every name in the tree stays in memory
    pub files: HashMap<u32, Vec<Entry>>,
    /// The tree flattened to rows; rebuilt when `stale`
    pub rows: Vec<Row>,
    pub stale: bool,
    pub picked: HashMap<PathBuf, u64>,
}

impl SpaceView {
    pub fn arrange(&mut self) {
        let Some(s) = self.space.as_ref().filter(|_| self.stale || self.rows.is_empty()) else { return };
        self.stale = false;
        self.rows.clear();
        let mut todo = vec![Row::Dir { id: 0, depth: 0 }];
        while let Some(row) = todo.pop() {
            self.rows.push(row);
            let Row::Dir { id, depth } = row else { continue };
            if !self.open.contains(&id) {
                continue;
            }
            let depth = depth + 1;
            let size = |i: &u32| s.dirs[*i as usize].size;
            let mut v: Vec<(u64, Row)> = s.kids.get(&id).into_iter().flatten().map(|i| (size(i), Row::Dir { id: *i, depth })).collect();
            v.extend(self.files.get(&id).into_iter().flatten().enumerate().map(|(k, e)| (e.size, Row::File { dir: id, at: k as u32, depth })));
            // A stack is last in, first out, so push the small ones first
            v.sort_by_key(|x| x.0);
            todo.extend(v.into_iter().map(|x| x.1));
        }
    }

    /// Deleted or moved away: remove it from the tree and subtract its size all the way up.
    pub fn forget(&mut self, gone: &HashSet<PathBuf>) {
        let Some(s) = &mut self.space else { return };
        for g in gone {
            let size = self.picked.remove(g);
            if let Some(id) = s.find(g) {
                if id != 0 {
                    s.remove(id);
                }
            } else if let Some(d) = g.parent().and_then(|d| s.find(d)) {
                let v = self.files.entry(d).or_default();
                let known = v.iter().position(|e| e.path == *g).map(|i| v.remove(i).size);
                let big = s.big.iter().find(|e| e.path == *g).map(|e| e.size);
                if let Some(n) = known.or(big).or(size) {
                    s.shrink(d, n, 1);
                }
            }
        }
        s.big.retain(|e| !gone.contains(&e.path));
        self.stale = true;
    }
}

pub struct CompareView {
    pub left: PathBuf,
    pub right: PathBuf,
    pub rows: Vec<compare::Row>,
    pub show_same: bool,
    pub picked: HashSet<usize>,
    pub diff: Option<(String, Vec<(jfiles_core::text::Mark, String)>)>,
}

pub struct Tab {
    pub id: u64,
    pub dir: PathBuf,
    pub back: Vec<PathBuf>,
    pub ahead: Vec<PathBuf>,
    pub view: View,
    pub all: Vec<Entry>,
    /// After filter and sort: which entries of `all` are shown
    pub rows: Vec<u32>,
    pub sel: HashSet<PathBuf>,
    pub cursor: usize,
    pub anchor: usize,
    pub sort: Sort,
    pub down: bool,
    pub filter: String,
    pub error: Option<String>,
    /// Running background work; stopped when the tab closes or changes folder
    pub work: Option<Arc<Progress>>,
    pub generation: u64,
    pub loading: bool,
    pub reveal: bool,
    /// What to select once it is read
    pub want: Vec<PathBuf>,
}

impl Tab {
    pub fn new(id: u64, dir: PathBuf) -> Tab {
        Tab {
            id, dir, back: vec![], ahead: vec![], view: View::Folder, all: vec![], rows: vec![], sel: HashSet::new(), cursor: 0, anchor: 0,
            sort: Sort::Name, down: false, filter: String::new(), error: None, work: None, generation: 0, loading: false, reveal: false, want: vec![],
        }
    }

    pub fn title(&self) -> String {
        match &self.view {
            View::Folder => short(&self.dir),
            View::Found { title, .. } => title.clone(),
            View::Space(_) => tr!("Space: {}", short(&self.dir)),
            View::Dup(_) => tr!("Duplicates: {}", short(&self.dir)),
            View::Compare(_) => tr!("Compare").into(),
        }
    }

    pub fn is_list(&self) -> bool {
        matches!(self.view, View::Folder | View::Found { .. })
    }

    pub fn entry(&self, row: usize) -> Option<&Entry> {
        self.rows.get(row).and_then(|i| self.all.get(*i as usize))
    }

    pub fn arrange(&mut self, hidden: bool) {
        let needle = self.filter.trim().to_lowercase();
        let found = !matches!(self.view, View::Folder);
        let mut keyed: Vec<(String, u32)> = self
            .all
            .iter()
            .enumerate()
            .filter(|(_, e)| hidden || found || !e.hidden)
            .map(|(i, e)| (e.name.to_lowercase(), i as u32))
            .filter(|(n, _)| needle.is_empty() || needle.split_whitespace().all(|w| n.contains(w)))
            .collect();
        let (all, sort, down) = (&self.all, self.sort, self.down);
        keyed.sort_by(|a, b| {
            let (x, y) = (&all[a.1 as usize], &all[b.1 as usize]);
            let by = match sort {
                Sort::Name => Ordering::Equal,
                Sort::Size => x.size.cmp(&y.size),
                Sort::Time => x.modified.cmp(&y.modified),
                Sort::Kind => x.ext().cmp(&y.ext()),
            };
            let by = if sort == Sort::Name { natural(&a.0, &b.0) } else { by };
            let by = if down { by.reverse() } else { by };
            y.is_dir.cmp(&x.is_dir).then(by).then_with(|| natural(&a.0, &b.0))
        });
        let at = self.entry(self.cursor).map(|e| e.path.clone());
        self.rows = keyed.into_iter().map(|k| k.1).collect();
        self.cursor = at
            .and_then(|p| self.rows.iter().position(|i| self.all[*i as usize].path == p))
            .unwrap_or(self.cursor.min(self.rows.len().saturating_sub(1)));
        self.anchor = self.cursor;
    }

    pub fn loaded(&mut self, all: Vec<Entry>, hidden: bool) {
        let at = self.entry(self.cursor).map(|e| e.path.clone());
        self.all = all;
        // Old row numbers do not match the new list, so sort first, then put the cursor back on the same file
        self.rows.clear();
        self.loading = false;
        self.error = None;
        if !self.want.is_empty() {
            self.sel = std::mem::take(&mut self.want).into_iter().collect();
            self.arrange(hidden);
            if let Some(i) = self.rows.iter().position(|i| self.sel.contains(&self.all[*i as usize].path)) {
                self.cursor = i;
                self.anchor = i;
                self.reveal = true;
            }
        } else {
            let old = self.cursor;
            self.arrange(hidden);
            self.cursor = at
                .and_then(|p| self.rows.iter().position(|i| self.all[*i as usize].path == p))
                .unwrap_or(old.min(self.rows.len().saturating_sub(1)));
            self.anchor = self.cursor;
        }
        if !self.sel.is_empty() {
            let here: HashSet<&PathBuf> = self.all.iter().map(|e| &e.path).collect();
            self.sel.retain(|p| here.contains(p));
        }
    }

    pub fn selected(&self) -> Vec<Entry> {
        if self.sel.is_empty() {
            return vec![];
        }
        self.rows.iter().map(|i| &self.all[*i as usize]).filter(|e| self.sel.contains(&e.path)).cloned().collect()
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        self.selected().into_iter().map(|e| e.path).collect()
    }

    pub fn pick(&mut self, row: usize, add: bool, range: bool) {
        let Some(p) = self.entry(row).map(|e| e.path.clone()) else { return };
        if range {
            if !add {
                self.sel.clear();
            }
            let (a, b) = (self.anchor.min(row), self.anchor.max(row));
            for i in a..=b {
                if let Some(e) = self.entry(i) {
                    let p = e.path.clone();
                    self.sel.insert(p);
                }
            }
        } else {
            if add {
                if !self.sel.remove(&p) {
                    self.sel.insert(p);
                }
            } else {
                self.sel.clear();
                self.sel.insert(p);
            }
            self.anchor = row;
        }
        self.cursor = row;
    }

    pub fn stop(&mut self) {
        if let Some(w) = self.work.take() {
            w.stop();
        }
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn short(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().into_owned())
}

/// "img2" sorts before "img10".
pub fn natural(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let run = |s: &[u8], mut k: usize| {
                while k < s.len() && s[k] == b'0' {
                    k += 1;
                }
                let from = k;
                while k < s.len() && s[k].is_ascii_digit() {
                    k += 1;
                }
                (from, k)
            };
            let ((s, e), (t, f)) = (run(a, i), run(b, j));
            let c = (e - s).cmp(&(f - t)).then_with(|| a[s..e].cmp(&b[t..f]));
            if c != Ordering::Equal {
                return c;
            }
            (i, j) = (e, f);
        } else {
            if a[i] != b[j] {
                return a[i].cmp(&b[j]);
            }
            i += 1;
            j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jfiles_core::fsx::Entry;

    #[test]
    fn tree_is_big_first_and_shrinks_when_things_go() {
        let t = tempfile::tempdir().unwrap();
        let put = |p: &str, n: usize| {
            let p = t.path().join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, vec![b'x'; n]).unwrap();
        };
        put("small/a.txt", 10);
        put("large/b.bin", 500);
        put("large/deep/c.bin", 300);
        put("mid.bin", 100);
        let mut v = SpaceView { space: Some(scan::space(t.path(), &Progress::default())), open: [0].into(), ..Default::default() };
        let files = |d: &Path| jfiles_core::fsx::list(d).unwrap().into_iter().filter(|e| !e.is_dir).collect::<Vec<_>>();
        v.files.insert(0, files(t.path()));
        v.arrange();
        let names = |v: &SpaceView| -> Vec<String> {
            let s = v.space.as_ref().unwrap();
            v.rows.iter().map(|r| match r {
                Row::Dir { id, .. } => format!("{}={}", s.dirs[*id as usize].name, s.dirs[*id as usize].size),
                Row::File { dir, at, .. } => v.files[dir][*at as usize].name.clone(),
            }).collect()
        };
        assert_eq!(names(&v), ["=910", "large=800", "mid.bin", "small=10"]);
        let s = v.space.as_ref().unwrap();
        assert_eq!((&*s.kinds[0].0, s.kinds[0].1, s.kinds[0].2), ("bin", 900, 3));
        let large = s.find(&t.path().join("large")).unwrap();
        v.open.insert(large);
        v.files.insert(large, files(&t.path().join("large")));
        v.stale = true;
        v.arrange();
        assert_eq!(names(&v), ["=910", "large=800", "b.bin", "deep=300", "mid.bin", "small=10"]);
        v.forget(&[t.path().join("large/b.bin"), t.path().join("small"), t.path().join("別的")].map(|p| p.components().collect()).into());
        v.arrange();
        assert_eq!(names(&v), ["=400", "large=300", "deep=300", "mid.bin"]);
    }

    #[test]
    fn a_shorter_folder_keeps_the_cursor_in_range() {
        let e = |n: usize| Entry { name: format!("{n}"), path: format!("/x/{n}").into(), is_dir: false, is_link: false, size: 0, modified: 0, created: 0, hidden: false, cloud: false };
        let mut t = Tab::new(1, "/x".into());
        t.loaded((0..21).map(e).collect(), false);
        t.pick(20, false, false);
        t.loaded((0..18).map(e).collect(), false);
        assert_eq!((t.cursor, t.sel.len()), (17, 0));
        t.pick(5, false, false);
        t.loaded((3..18).map(e).collect(), false);
        assert_eq!(t.entry(t.cursor).unwrap().name, "5");
        t.loaded(vec![], false);
        assert_eq!(t.cursor, 0);
    }
    #[test]
    fn numbers_sort_as_numbers() {
        let mut v = vec!["圖10", "圖2", "圖02b", "圖1", "a"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["a", "圖1", "圖2", "圖02b", "圖10"]);
    }
}
