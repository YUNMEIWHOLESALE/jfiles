//! Take a look at a folder: what is in it, what is messy, how it could be tidied. Computed here only: no AI, no contents read.
use crate::{key, tr};
use crate::{fsx::Entry, human, when};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    /// One sentence for the AI
    Ask(String),
    /// Compares contents, needs no AI
    Dup,
}

#[derive(Debug, Clone)]
pub struct Tip {
    pub title: String,
    pub why: String,
    pub act: Do,
}

#[derive(Debug, Clone, Default)]
pub struct Sense {
    pub files: usize,
    pub dirs: usize,
    pub size: u64,
    /// (kind, count, size), most first
    pub kinds: Vec<(&'static str, usize, u64)>,
    pub tips: Vec<Tip>,
}

pub fn kind(ext: &str) -> &'static str {
    match ext {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "svg" | "heic" | "tif" | "tiff" | "psd" | "ai" => key!("Pictures"),
        "mp4" | "mov" | "mkv" | "avi" | "webm" | "m4v" => key!("Videos"),
        "mp3" | "wav" | "m4a" | "flac" | "aac" | "ogg" => key!("Audio"),
        "pdf" => "PDF",
        "xls" | "xlsx" | "xlsm" | "csv" | "ods" => key!("Spreadsheets"),
        "doc" | "docx" | "txt" | "md" | "rtf" | "odt" => key!("Documents"),
        "ppt" | "pptx" | "key" => key!("Slides"),
        "zip" | "7z" | "rar" | "gz" | "tar" => key!("Archives"),
        "exe" | "msi" | "dmg" | "pkg" | "apk" | "msix" | "deb" => key!("Installers"),
        "lnk" | "url" | "webloc" => key!("Shortcuts"),
        "crdownload" | "part" | "download" | "tmp" => key!("Unfinished downloads"),
        _ => key!("Other"),
    }
}

/// "report (1).pdf" → "report.pdf"
fn original(name: &str) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let (head, n) = stem.strip_suffix(')')?.rsplit_once('(')?;
    (n.len() < 4 && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())).then(|| {
        let head = head.trim_end();
        if ext.is_empty() { head.to_string() } else { format!("{head}.{ext}") }
    })
}

pub fn look(items: &[Entry], now: i64) -> Sense {
    let files: Vec<&Entry> = items.iter().filter(|e| !e.is_dir && !e.is_link).collect();
    let mut s = Sense { files: files.len(), dirs: items.iter().filter(|e| e.is_dir).count(), size: files.iter().map(|e| e.size).sum(), ..Default::default() };
    let mut by: HashMap<&'static str, (usize, u64)> = HashMap::new();
    for e in &files {
        let k = by.entry(kind(&e.ext())).or_default();
        *k = (k.0 + 1, k.1 + e.size);
    }
    s.kinds = by.into_iter().map(|(k, (n, b))| (k, n, b)).collect();
    s.kinds.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));

    // A desktop with only shortcuts is not messy
    let loose = files.iter().filter(|e| kind(&e.ext()) != "Shortcuts").count();
    let real: Vec<_> = s.kinds.iter().filter(|k| k.0 != "Shortcuts" && k.0 != "Other").collect();
    if loose >= 8 && real.len() >= 3 {
        let list: Vec<_> = real.iter().take(4).map(|k| format!("{} {}", crate::lang::t(k.0), k.1)).collect();
        s.tips.push(Tip {
            title: tr!("Sort into folders by kind").into(),
            why: tr!("{0} files are mixed together: {1}", loose, list.join(tr!(", "))),
            act: Do::Ask("Sort the files into subfolders by file type. Leave shortcuts and existing folders alone. Do not delete anything.".into()),
        });
    }
    let months: HashSet<String> = files.iter().map(|e| when::date(e.modified).chars().take(7).collect()).collect();
    if loose >= 15 && months.len() >= 3 {
        s.tips.push(Tip {
            title: tr!("File by month").into(),
            why: tr!("These files span {} months", months.len()),
            act: Do::Ask("Sort the files into year-month subfolders by modified time, for example 2026-12. Leave shortcuts and existing folders alone. Do not delete anything.".into()),
        });
    }
    let have: HashMap<&str, u64> = files.iter().map(|e| (e.name.as_str(), e.size)).collect();
    let copies: Vec<_> = files.iter().filter(|e| e.size > 0 && original(&e.name).is_some_and(|o| have.get(o.as_str()) == Some(&e.size))).collect();
    if !copies.is_empty() {
        s.tips.push(Tip {
            title: tr!("Find repeated downloads").into(),
            why: tr!("Names ending in (1) or (2) with the same size: {0}, {1} in total", copies.len(), human(copies.iter().map(|e| e.size).sum())),
            act: Do::Dup,
        });
    }
    let setups: Vec<_> = files.iter().filter(|e| kind(&e.ext()) == "Installers" && now - e.modified > 30 * 86400).collect();
    if !setups.is_empty() {
        s.tips.push(Tip {
            title: tr!("Clear old installers").into(),
            why: tr!("Installers untouched for over a month: {0}, {1} in total", setups.len(), human(setups.iter().map(|e| e.size).sum())),
            act: Do::Ask("Look only at installers (exe, msi, dmg, pkg, apk and so on). List as trash those older than a month that look like setup programs, and say in why which software it is. Do not list portable tools that run without installing. Leave every other file alone.".into()),
        });
    }
    let old = files.iter().filter(|e| now - e.modified > 365 * 86400 && kind(&e.ext()) != "Shortcuts").count();
    if old >= 5 {
        s.tips.push(Tip {
            title: tr!("Put old files away").into(),
            why: tr!("Files not changed for over a year: {}", old),
            act: Do::Ask("Move files not modified for over a year into subfolders of one archive folder by year, for example Old/2025. Leave shortcuts, existing folders and all other files alone. Do not delete anything.".into()),
        });
    }
    s
}

/// The button that needs no typing.
pub const AUTO: &str = "Tidy this folder so that anything can be found at a glance. Do the whole job in one go, not just a few files.
- First work out what the folder is mainly for. Keep things of the same customer, project, product or event together; sort by kind or by year and month only when there is no such link.
- If the list already has a fitting folder, use it instead of making another with a similar meaning. At most 10 new folders.
- Unnamed folders (New folder, 新增資料夾): look at what is inside, then give them a clear name or move them whole into a fitting folder.
- Files whose names say nothing but whose thumbnail or opening text you can see: give them a clear name with the date in front (YYYYMMDD_). If you did not see the content, do not invent a name; file them by date or kind.
- Confirmed identical copies, old installers and unfinished downloads: list them as trash with a reason. The user ticks them.
- Do not touch shortcuts.
In answer, use two or three plain sentences: what is here, how you will sort it, what you left alone. Do not list file names.";

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, size: u64, modified: i64) -> Entry {
        Entry { name: name.into(), path: name.into(), is_dir: false, is_link: false, size, modified, created: 0, hidden: false, cloud: false }
    }

    #[test]
    fn notices_a_messy_folder() {
        let now = 1_800_000_000;
        let day = 86400;
        let mut v: Vec<Entry> = (0..6).map(|i| e(&format!("照片{i}.jpg"), 10, now - i * 40 * day)).collect();
        v.extend((0..6).map(|i| e(&format!("報價{i}.pdf"), 20 + i as u64, now - 400 * day)));
        v.extend([e("報價1 (1).pdf", 21, now), e("報價2 (1).pdf", 999, now), e("說明 (草稿).txt", 5, now), e("裝機.exe", 100, now - 60 * day), e("新裝.exe", 100, now)]);
        let s = look(&v, now);
        assert_eq!((s.files, s.dirs), (17, 0));
        let t: Vec<_> = s.tips.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(t, ["Sort into folders by kind", "File by month", "Find repeated downloads", "Clear old installers", "Put old files away"]);
        assert!(s.tips[2].why.contains("size: 1,")); // Different sizes do not count
        assert!(s.tips[3].why.contains("month: 1,"));
    }

    #[test]
    fn a_tidy_folder_has_nothing_to_say() {
        let v: Vec<Entry> = (0..30).map(|i| e(&format!("程式{i}.lnk"), 1, i)).collect();
        assert!(look(&v, 100).tips.is_empty());
        assert!(look(&[], 100).tips.is_empty());
    }
}
