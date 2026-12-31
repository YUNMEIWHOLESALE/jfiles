//! Interface text. The code holds English; other languages live in `lang/*.json`, and a missing sentence shows in English.
//! To add a language: add one JSON file and one line in `LANGS` below.
use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::OnceLock;

pub struct Lang {
    pub code: &'static str,
    /// Its name, written in its own script
    pub name: &'static str,
    /// How to tell the AI to answer in this language
    pub spoken: &'static str,
    json: &'static str,
}

pub static LANGS: [Lang; 6] = [
    Lang { code: "en", name: "English", spoken: "the language of the user's request (English if unclear)", json: "{}" },
    Lang { code: "zh-TW", name: "繁體中文", spoken: "Traditional Chinese as used in Taiwan (繁體中文，台灣用語)", json: include_str!("../lang/zh-TW.json") },
    Lang { code: "zh-CN", name: "简体中文", spoken: "Simplified Chinese (简体中文)", json: include_str!("../lang/zh-CN.json") },
    Lang { code: "ja", name: "日本語", spoken: "Japanese (日本語)", json: include_str!("../lang/ja.json") },
    Lang { code: "ko", name: "한국어", spoken: "Korean (한국어)", json: include_str!("../lang/ko.json") },
    Lang { code: "es", name: "Español", spoken: "Spanish (español)", json: include_str!("../lang/es.json") },
];

static NOW: AtomicUsize = AtomicUsize::new(0);
static TABLES: [OnceLock<HashMap<String, String>>; LANGS.len()] = [const { OnceLock::new() }; LANGS.len()];

fn table(i: usize) -> &'static HashMap<String, String> {
    TABLES[i].get_or_init(|| serde_json::from_str(LANGS[i].json).unwrap_or_default())
}

pub fn code() -> &'static str {
    LANGS[NOW.load(Relaxed)].code
}

pub fn spoken() -> &'static str {
    LANGS[NOW.load(Relaxed)].spoken
}

pub fn set(code: &str) {
    if let Some(i) = LANGS.iter().position(|l| l.code == code) {
        NOW.store(i, Relaxed);
    }
}

/// Map system names such as "zh-Hant-HK" or "ja_JP.UTF-8" to a language we have.
pub fn pick(system: &str) -> &'static str {
    let s = system.to_lowercase().replace('_', "-");
    if s.starts_with("zh") {
        let trad = ["hant", "-tw", "-hk", "-mo"].iter().any(|x| s.contains(x));
        return if trad { "zh-TW" } else { "zh-CN" };
    }
    let head = s.split(['-', '.']).next().unwrap_or_default();
    LANGS.iter().find(|l| l.code == head).map_or("en", |l| l.code)
}

/// Look up one sentence. Normally use `tr!`; this is for text held in a variable.
pub fn t(key: &'static str) -> &'static str {
    table(NOW.load(Relaxed)).get(key).map_or(key, |s| s)
}

/// Replace `{}`, `{0}`, `{1}` with the values.
pub fn fill(text: &str, args: &[&dyn Display]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(text.len() + 16);
    let (mut rest, mut next) = (text, 0);
    while let Some(a) = rest.find('{') {
        let Some(b) = rest[a..].find('}').map(|b| a + b) else { break };
        out.push_str(&rest[..a]);
        let i = rest[a + 1..b].parse().unwrap_or(next);
        next += 1;
        match args.get(i) {
            Some(x) => {
                let _ = write!(out, "{x}");
            }
            None => out.push_str(&rest[a..=b]),
        }
        rest = &rest[b + 1..];
    }
    out + rest
}

/// `tr!("Stop")` gives `&'static str`; `tr!("{} free", x)` gives `String`.
#[macro_export]
macro_rules! tr {
    ($key:literal) => { $crate::lang::t($key) };
    ($key:literal, $($x:expr),+ $(,)?) => { $crate::lang::fill($crate::lang::t($key), &[$(&$x as &dyn ::std::fmt::Display),+]) };
}

/// Constant tables can only hold the original; `lang::t` looks it up when shown. The mark tells the test that it needs translating.
#[macro_export]
macro_rules! key {
    ($key:literal) => { $key };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Collect the text of every `tr!("…")` and `key!("…")` in the source.
    fn keys(dir: &Path, out: &mut Vec<String>) {
        for f in std::fs::read_dir(dir).unwrap().flatten().filter(|f| f.file_name() != "lang.rs") {
            let s = std::fs::read_to_string(f.path()).unwrap();
            for mark in ["tr!(", "key!("] {
                for (i, _) in s.match_indices(mark) {
                    let rest = s[i + mark.len()..].trim_start();
                    let mut it = serde_json::Deserializer::from_str(rest).into_iter::<String>();
                    out.push(it.next().unwrap_or_else(|| panic!("{:?}", f.path())).unwrap_or_else(|e| panic!("{:?} {e}: {}", f.path(), &rest[..rest.len().min(60)])));
                }
            }
        }
    }

    fn holes(s: &str) -> Vec<&str> {
        let mut v: Vec<_> = s.split('{').skip(1).filter_map(|x| x.split_once('}').map(|x| x.0)).collect();
        v.sort();
        v
    }

    #[test]
    fn every_language_has_every_sentence() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut used = vec![];
        keys(&here.join("src"), &mut used);
        keys(&here.join("../../app/src"), &mut used);
        used.sort();
        used.dedup();
        assert!(used.len() > 300, "{}", used.len());
        for l in &LANGS[1..] {
            let table: HashMap<String, String> = serde_json::from_str(l.json).unwrap();
            let missing: Vec<_> = used.iter().filter(|k| !table.contains_key(*k)).collect();
            assert!(missing.is_empty(), "{} is missing: {missing:#?}", l.code);
            let extra: Vec<_> = table.keys().filter(|k| !used.contains(k)).collect();
            assert!(extra.is_empty(), "{} has sentences nobody uses: {extra:#?}", l.code);
            for (k, v) in &table {
                assert_eq!(holes(k), holes(v), "{}: {k}", l.code);
                assert!(!v.trim().is_empty(), "{}: {k}", l.code);
            }
        }
    }

    #[test]
    fn fills_in_any_order() {
        assert_eq!(fill("{} files", &[&3]), "3 files");
        assert_eq!(fill("{1} 的 {0}", &[&"a", &"b"]), "b 的 a");
        assert_eq!(fill("{0} {5} {", &[&"{1}"]), "{1} {5} {");
    }

    #[test]
    fn understands_system_names() {
        for (a, b) in [("zh-Hant-TW", "zh-TW"), ("zh_HK.UTF-8", "zh-TW"), ("zh-Hans-CN", "zh-CN"), ("ja_JP.UTF-8", "ja"), ("es-MX", "es"), ("ko", "ko"), ("fr-FR", "en"), ("C.UTF-8", "en"), ("", "en")] {
            assert_eq!(pick(a), b, "{a}");
        }
    }
}
