//! Measure speed, read only: cargo run --release --example measure -- <folder> [space|find|list|dup]
use jfiles_core::*;
use std::sync::Mutex;
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let root = std::path::Path::new(&a[1]);
    let pr = Progress::default();
    let t = Instant::now();
    match a.get(2).map(|s| s.as_str()).unwrap_or("space") {
        "list" => println!("listed {} items, {:?}", fsx::list(root).unwrap().len(), t.elapsed()),
        "find" => {
            let out = Mutex::new(vec![]);
            let q = scan::Query { after: Some(when::days_ago(6)), ..Default::default() };
            scan::find(root, &q, &pr, &out, 100_000);
            println!("{} changed in 7 days, {} looked at, {:?}", out.lock().unwrap().len(), pr.files.load(std::sync::atomic::Ordering::Relaxed), t.elapsed());
        }
        "dup" => {
            let g = dup::find(root, 1 << 20, &pr);
            println!("{} duplicate groups, {} wasted, {:?}", g.len(), human(g.iter().map(|g| g.waste()).sum()), t.elapsed());
        }
        _ => {
            let s = scan::space(root, &pr);
            println!("{} files, {} folders, {}, {} unreadable, {:?}", s.dirs[0].files, s.dirs.len(), human(s.dirs[0].size), s.denied, t.elapsed());
            for i in s.kids.get(&0).into_iter().flatten().take(8) {
                println!("  {:>10}  {}", human(s.dirs[*i as usize].size), s.dirs[*i as usize].name);
            }
            println!("{} places can be regenerated, {}", s.junk.len(), human(s.junk.iter().map(|j| s.dirs[j.0 as usize].size).sum()));
        }
    }
}
