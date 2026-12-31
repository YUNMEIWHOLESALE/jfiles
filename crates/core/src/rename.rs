//! Batch rename: work out the new names for people to see, and mark problems right there.
use crate::tr;
use crate::{fsx, fsx::Entry, when};
use std::collections::HashMap;

#[derive(Clone, Default)]
pub struct Spec {
    pub find: String,
    pub with: String,
    /// Empty keeps the old name. {name} {n} {date} {ext} can be used
    pub template: String,
    pub start: usize,
    pub digits: usize,
}

pub struct New {
    pub name: String,
    pub problem: Option<String>,
}

pub fn preview(items: &[Entry], s: &Spec) -> Vec<New> {
    let mut out: Vec<New> = items
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let (stem, ext) = match e.name.rsplit_once('.') {
                Some((a, b)) if !e.is_dir && !a.is_empty() => (a.to_string(), format!(".{b}")),
                _ => (e.name.clone(), String::new()),
            };
            let stem = if s.find.is_empty() { stem } else { stem.replace(&s.find, &s.with) };
            let name = if s.template.trim().is_empty() {
                stem + &ext
            } else {
                let n = format!("{:0w$}", s.start + i, w = s.digits.clamp(1, 9));
                let has_ext = s.template.contains("{ext}");
                let t = s.template.replace("{name}", &stem).replace("{n}", &n).replace("{date}", &when::date(e.modified)).replace("{ext}", ext.trim_start_matches('.'));
                if has_ext { t } else { t + &ext }
            };
            let problem = fsx::check_name(&name).err();
            New { name, problem }
        })
        .collect();
    let mut seen: HashMap<(Option<std::path::PathBuf>, String), usize> = HashMap::new();
    let key = |e: &Entry, n: &str| (e.path.parent().map(Into::into), n.to_lowercase());
    for (e, n) in items.iter().zip(&out) {
        *seen.entry(key(e, &n.name)).or_default() += 1;
    }
    let mine: std::collections::HashSet<_> = items.iter().map(|e| key(e, &e.name)).collect();
    for (e, n) in items.iter().zip(&mut out) {
        if n.problem.is_some() || n.name == e.name {
            continue;
        }
        if seen[&key(e, &n.name)] > 1 {
            n.problem = Some(tr!("same name as another one in this batch").into());
        } else if !mine.contains(&key(e, &n.name)) && fsx::exists(&e.path.with_file_name(&n.name)) {
            n.problem = Some(tr!("the folder already has this name").into());
        }
    }
    out
}
