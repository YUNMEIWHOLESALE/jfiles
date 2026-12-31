//! Find duplicates: compare size, then 64 KB at both ends, and only then the whole file with BLAKE3. Most files are never read at all.
use crate::{fsx::Entry, scan, Progress};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

pub struct Group {
    pub size: u64,
    /// Oldest first; the oldest is usually the original
    pub files: Vec<Entry>,
}

impl Group {
    pub fn waste(&self) -> u64 {
        self.size * (self.files.len() as u64 - 1)
    }
}

struct V(u64, Vec<Entry>);
impl scan::Visit for V {
    fn dir(&mut self, _: u32, _: u32, _: &Path, es: &[Entry], down: &mut dyn FnMut(&Entry) -> u32) {
        for e in es {
            if e.is_dir {
                if !crate::clean::system(&e.name) {
                    down(e);
                }
            } else if !e.is_link && !e.cloud && e.size >= self.0 {
                self.1.push(e.clone());
            }
        }
    }
}

const EDGE: u64 = 64 << 10;

fn edge_hash(p: &Path, size: u64) -> io::Result<blake3::Hash> {
    let mut f = File::open(p)?;
    let mut h = blake3::Hasher::new();
    let mut buf = Vec::with_capacity(EDGE as usize);
    (&mut f).take(EDGE).read_to_end(&mut buf)?;
    h.update(&buf);
    if size > EDGE {
        buf.clear();
        f.seek(SeekFrom::Start((size - EDGE).max(EDGE)))?;
        f.take(EDGE).read_to_end(&mut buf)?;
        h.update(&buf);
    }
    Ok(h.finalize())
}

pub fn full_hash(p: &Path, pr: &Progress) -> io::Result<blake3::Hash> {
    let mut f = File::open(p)?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if pr.cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(h.finalize());
        }
        h.update(&buf[..n]);
        pr.bytes.fetch_add(n as u64, Relaxed);
    }
}

fn split<K: std::hash::Hash + Eq + Send>(groups: Vec<Vec<Entry>>, n: usize, pr: &Progress, key: impl Fn(&Entry) -> Option<K> + Sync) -> Vec<Vec<Entry>> {
    let flat: Vec<(usize, Entry)> = groups.into_iter().enumerate().flat_map(|(i, g)| g.into_iter().map(move |e| (i, e))).collect();
    let next = AtomicUsize::new(0);
    let out: Mutex<HashMap<(usize, K), Vec<Entry>>> = Mutex::default();
    std::thread::scope(|s| {
        for _ in 0..n {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Relaxed);
                let Some((g, e)) = flat.get(i) else { return };
                if pr.cancelled() {
                    return;
                }
                pr.at(&e.path);
                if let Some(k) = key(e) {
                    out.lock().unwrap().entry((*g, k)).or_default().push(e.clone());
                }
            });
        }
    });
    out.into_inner().unwrap().into_values().filter(|v| v.len() > 1).collect()
}

pub fn find(root: &Path, min: u64, pr: &Progress) -> Vec<Group> {
    let (parts, _) = scan::walk(root, pr, || V(min.max(1), vec![]));
    let mut by_size: HashMap<u64, Vec<Entry>> = HashMap::new();
    for e in parts.into_iter().flat_map(|p| p.1) {
        by_size.entry(e.size).or_default().push(e);
    }
    let mut groups: Vec<Vec<Entry>> = by_size.into_values().filter(|v| v.len() > 1).collect();
    // Two names of the same file (hard links) are not duplicates; deleting one frees nothing
    for g in &mut groups {
        let mut seen = HashSet::new();
        g.retain(|e| same_file::Handle::from_path(&e.path).is_ok_and(|h| seen.insert(h)));
    }
    groups.retain(|g| g.len() > 1);
    pr.bytes.store(0, Relaxed);
    let n = scan::threads(root).min(4);
    let groups = split(groups, n, pr, |e| edge_hash(&e.path, e.size).ok());
    let need: u64 = groups.iter().flatten().filter(|e| e.size > EDGE * 2).map(|e| e.size).sum();
    pr.bytes_total.store(need, Relaxed);
    let groups = split(groups, n, pr, |e| {
        // If both ends already cover the file, do not read it again
        if e.size <= EDGE * 2 { Some(None) } else { full_hash(&e.path, pr).ok().map(Some) }
    });
    if pr.cancelled() {
        return vec![];
    }
    let mut out: Vec<Group> = groups
        .into_iter()
        .map(|mut files| {
            files.sort_by(|a, b| (a.modified, &a.path).cmp(&(b.modified, &b.path)));
            Group { size: files[0].size, files }
        })
        .collect();
    out.sort_by_key(|g| std::cmp::Reverse(g.waste()));
    out
}
