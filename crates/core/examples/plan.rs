//! Only make a plan, touch nothing: see what an AI would do with a folder. Usage: plan <claude|codex|agy> <folder> [request] [peek]. Set JFILES_LANG for the language.
use jfiles_core::{ai, fsx, peek, sense};
use std::collections::BTreeMap;
fn main() {
    jfiles_core::lang::set(&std::env::var("JFILES_LANG").unwrap_or_default());
    let a: Vec<String> = std::env::args().collect();
    let who = ai::Who::ALL.into_iter().find(|w| w.cmd() == a[1]).expect("unknown AI");
    let root = std::path::PathBuf::from(&a[2]);
    let mut items: Vec<_> = fsx::list(&root).unwrap().into_iter().filter(|e| !e.hidden).collect();
    ai::order(&mut items);
    let deep = a.get(4).is_some_and(|x| x == "peek");
    let ask = a.get(3).map(String::as_str).filter(|s| !s.is_empty()).unwrap_or(sense::AUTO);
    let t = std::time::Instant::now();
    let s = peek::gather(&items, deep, deep && who.sees(), &false.into());
    println!("looked in {} s: {} pictures, {} documents, {} copies", t.elapsed().as_secs_f32(), s.pictures, s.papers, s.copies.len());
    let p = ai::prompt(ask, &root, &items, &s.notes);
    let raw = ai::ask(who, &p, s.sheet.as_deref(), &false.into()).unwrap_or_else(|e| panic!("{e}"));
    println!("{} items, {} chars asked, {} chars answered, {} s", items.len(), p.chars().count(), raw.chars().count(), t.elapsed().as_secs());
    let r = ai::parse(&raw, &root, &items).unwrap();
    println!("answer: {}\nrefused {}: {:?}", r.answer, r.refused.len(), r.refused.iter().take(5).collect::<Vec<_>>());
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for s in &r.steps {
        let (k, n) = match (&s.act, &s.item) {
            (ai::Act::Move(to), Some(e)) => (to.parent().unwrap().strip_prefix(&root).unwrap().display().to_string(), { let n = to.file_name().unwrap().to_string_lossy().into_owned(); if n == e.name { n } else { format!("{} → {n}", e.name) } }),
            (ai::Act::Trash, Some(e)) => ("[trash]".into(), format!("{} ({})", e.name, s.why)),
            (_, _) => ("[mkdir]".into(), String::new()),
        };
        by.entry(k).or_default().push(n);
    }
    println!("{} steps", r.steps.len());
    for (k, v) in by {
        println!("  {k}: {}, e.g. {}", v.len(), v.iter().take(4).cloned().collect::<Vec<_>>().join(" | "));
    }
}
