//! Read text files for people: UTF-8, UTF-16, otherwise Big5 (common in older files and CSV exports from Taiwan).
use std::io::{self, Read};
use std::path::Path;

/// Read the first `max` bytes. None means it is binary. The second value: was only part of it read?
pub fn read(p: &Path, max: u64) -> io::Result<Option<(String, bool)>> {
    let f = std::fs::File::open(p)?;
    let len = f.metadata()?.len();
    let mut b = Vec::new();
    f.take(max).read_to_end(&mut b)?;
    Ok(decode(&b).map(|t| (t, len > max)))
}

pub fn decode(b: &[u8]) -> Option<String> {
    if let Some((enc, _)) = encoding_rs::Encoding::for_bom(b) {
        return Some(enc.decode(b).0.into_owned());
    }
    if b.iter().take(8192).any(|c| *c == 0) {
        return None;
    }
    match std::str::from_utf8(b) {
        Ok(s) => Some(s.to_string()),
        // Cut right in the middle of a character
        Err(e) if e.error_len().is_none() => Some(String::from_utf8_lossy(&b[..e.valid_up_to()]).into_owned()),
        Err(_) => {
            let (s, _, bad) = encoding_rs::BIG5.decode(b);
            Some(if bad { String::from_utf8_lossy(b).into_owned() } else { s.into_owned() })
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mark {
    Same,
    Left,
    Right,
    Gap,
}

/// Differences line by line, keeping 3 lines around each change.
pub fn diff(a: &str, b: &str) -> Vec<(Mark, String)> {
    use similar::{ChangeTag, TextDiff};
    let d = TextDiff::from_lines(a, b);
    let mut out = Vec::new();
    for (i, group) in d.grouped_ops(3).iter().enumerate() {
        if i > 0 {
            out.push((Mark::Gap, "⋯".into()));
        }
        for op in group {
            for c in d.iter_changes(op) {
                let m = match c.tag() {
                    ChangeTag::Equal => Mark::Same,
                    ChangeTag::Delete => Mark::Left,
                    ChangeTag::Insert => Mark::Right,
                };
                out.push((m, c.to_string().trim_end_matches(['\r', '\n']).to_string()));
            }
        }
    }
    out
}
