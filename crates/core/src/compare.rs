//! How two folders differ. Same size but different time gets its contents compared; nothing is guessed.
use crate::{dup, fsx::Entry, scan, Progress};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum State {
    OnlyLeft,
    OnlyRight,
    LeftNewer,
    RightNewer,
    /// Different contents with the same time
    Differ,
    Same,
    /// Unreadable or only in the cloud, so it cannot be confirmed
    Unknown,
}

pub struct Row {
    pub rel: PathBuf,
    pub left: Option<Entry>,
    pub right: Option<Entry>,
    pub state: State,
}

struct V(Arc<PathBuf>, bool, HashMap<String, (PathBuf, Entry)>);
impl scan::Visit for V {
    fn dir(&mut self, _: u32, _: u32, _: &Path, es: &[Entry], down: &mut dyn FnMut(&Entry) -> u32) {
        for e in es {
            if e.is_dir {
                if !self.1 && crate::clean::noise(&e.name) {
                    continue;
                }
                down(e);
            }
            if let Ok(rel) = e.path.strip_prefix(&*self.0) {
                let s = rel.to_string_lossy().replace('\\', "/");
                // File names on Windows and macOS ignore case
                let key = if cfg!(target_os = "linux") { s } else { s.to_lowercase() };
                self.2.insert(key, (rel.to_path_buf(), e.clone()));
            }
        }
    }
}

fn collect(root: &Path, deep: bool, pr: &Progress) -> HashMap<String, (PathBuf, Entry)> {
    let r = Arc::new(root.to_path_buf());
    let (parts, _) = scan::walk(root, pr, || V(r.clone(), deep, HashMap::new()));
    parts.into_iter().flat_map(|p| p.2).collect()
}

pub fn compare(left: &Path, right: &Path, deep: bool, pr: &Progress) -> Vec<Row> {
    let (l, mut r) = std::thread::scope(|s| {
        let a = s.spawn(|| collect(left, deep, pr));
        let b = collect(right, deep, pr);
        (a.join().unwrap_or_default(), b)
    });
    pr.bytes.store(0, std::sync::atomic::Ordering::Relaxed);
    let mut rows: BTreeMap<String, Row> = BTreeMap::new();
    for (k, (rel, a)) in l {
        if pr.cancelled() {
            return vec![];
        }
        let b = r.remove(&k).map(|x| x.1);
        let state = match &b {
            None => State::OnlyLeft,
            Some(b) => judge(&a, b, pr),
        };
        rows.insert(k, Row { rel, left: Some(a), right: b, state });
    }
    for (k, (rel, b)) in r {
        rows.insert(k, Row { rel, left: None, right: Some(b), state: State::OnlyRight });
    }
    // When a whole folder is on one side only, listing the folder is enough
    let lonely = |s: State| matches!(s, State::OnlyLeft | State::OnlyRight);
    let tops: Vec<String> = rows
        .iter()
        .filter(|(_, r)| lonely(r.state) && r.left.as_ref().or(r.right.as_ref()).is_some_and(|e| e.is_dir))
        .map(|(k, _)| format!("{k}/"))
        .collect();
    let tops: std::collections::HashSet<String> = tops.into_iter().collect();
    rows.into_iter()
        .filter(|(k, _)| !k.match_indices('/').any(|(i, _)| tops.contains(&k[..=i])))
        .map(|(_, r)| r)
        .collect()
}

fn judge(a: &Entry, b: &Entry, pr: &Progress) -> State {
    if a.is_dir && b.is_dir {
        return State::Same;
    }
    let newer = |same: State| match a.modified - b.modified {
        // FAT and some NAS devices only store time to 2 seconds
        -2..=2 => same,
        d if d > 0 => State::LeftNewer,
        _ => State::RightNewer,
    };
    if a.is_dir != b.is_dir || a.size != b.size {
        return newer(State::Differ);
    }
    if (a.modified - b.modified).abs() <= 2 {
        return State::Same;
    }
    if a.cloud || b.cloud {
        return State::Unknown;
    }
    pr.at(&a.path);
    match (dup::full_hash(&a.path, pr), dup::full_hash(&b.path, pr)) {
        (Ok(x), Ok(y)) if x == y => State::Same,
        (Ok(_), Ok(_)) => newer(State::Differ),
        _ => State::Unknown,
    }
}
