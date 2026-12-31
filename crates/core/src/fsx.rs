//! The lowest level of file actions. The rules: never follow links, never overwrite, never pull down cloud files.
use crate::tr;
use crate::when;
use std::ffi::OsStr;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    /// Symlinks, junctions, mount points: visible, but nothing recursive ever enters them.
    pub is_link: bool,
    pub size: u64,
    pub modified: i64,
    pub created: i64,
    pub hidden: bool,
    /// Files that are only in the cloud; reading them would start a download.
    pub cloud: bool,
}

impl Entry {
    pub fn from_meta(path: PathBuf, m: &Metadata) -> Entry {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let is_link = m.file_type().is_symlink();
        let link_to_dir = is_link && fs::metadata(&path).map(|t| t.is_dir()).unwrap_or(false);
        Entry {
            hidden: hidden(&name, m),
            cloud: cloud(m),
            is_dir: m.is_dir() || link_to_dir,
            is_link,
            size: if m.is_file() { m.len() } else { 0 },
            modified: m.modified().map(when::secs).unwrap_or(0),
            created: m.created().map(when::secs).unwrap_or(0),
            name,
            path,
        }
    }
    pub fn read(path: &Path) -> io::Result<Entry> {
        Ok(Entry::from_meta(path.to_path_buf(), &fs::symlink_metadata(path)?))
    }
    pub fn ext(&self) -> String {
        if self.is_dir {
            return String::new();
        }
        Path::new(&self.name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
    }
}

#[cfg(windows)]
// Names starting with "." are mostly settings folders of programs; hide them as macOS and Linux do
fn hidden(name: &str, m: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    name.starts_with('.') || m.file_attributes() & 0x2 != 0
}
#[cfg(not(windows))]
fn hidden(name: &str, _: &Metadata) -> bool {
    name.starts_with('.')
}

#[cfg(windows)]
pub fn cloud(m: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // RECALL_ON_DATA_ACCESS | RECALL_ON_OPEN | OFFLINE
    m.file_attributes() & (0x0040_0000 | 0x0004_0000 | 0x1000) != 0
}
#[cfg(target_os = "macos")]
pub fn cloud(m: &Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    m.st_flags() & 0x4000_0000 != 0 // SF_DATALESS
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn cloud(_: &Metadata) -> bool {
    false
}

/// List a folder. On Windows the listing already carries size and time, so no extra query per file.
pub fn list(dir: &Path) -> io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir)? {
        let Ok(e) = e else { continue };
        let Ok(m) = e.metadata() else { continue };
        out.push(Entry::from_meta(e.path(), &m));
    }
    Ok(out)
}

pub fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// Names must work on all three systems, so USB sticks and NAS devices do not get into trouble.
pub fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name == "." || name == ".." {
        return Err(tr!("The name is empty").into());
    }
    if let Some(c) = name.chars().find(|c| (*c as u32) < 32 || "<>:\"/\\|?*".contains(*c)) {
        return Err(tr!("A name cannot contain “{}”", c.escape_default()));
    }
    if name.ends_with(' ') || name.ends_with('.') {
        return Err(tr!("A name cannot end with a space or a dot").into());
    }
    let stem = name.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let numbered = |p: &str| stem.strip_prefix(p).is_some_and(|n| n.len() == 1 && n != "0" && n.as_bytes()[0].is_ascii_digit());
    if ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || numbered("COM") || numbered("LPT") {
        return Err(tr!("“{}” is reserved by Windows", stem));
    }
    if name.encode_utf16().count() > 255 {
        return Err(tr!("The name is too long").into());
    }
    Ok(())
}

/// A name nobody uses in this folder yet: "report (2).pdf".
pub fn free_name(target: &Path) -> PathBuf {
    if !exists(target) {
        return target.to_path_buf();
    }
    let dir = target.parent().unwrap_or(Path::new(""));
    let is_dir = target.is_dir();
    let whole = target.file_name().unwrap_or_default();
    let (stem, ext) = if is_dir {
        (whole.to_os_string(), None)
    } else {
        (target.file_stem().unwrap_or_default().to_os_string(), target.extension())
    };
    for n in 2.. {
        let mut name = stem.clone();
        name.push(format!(" ({n})"));
        if let Some(e) = ext {
            name.push(".");
            name.push(e);
        }
        let p = dir.join(name);
        if !exists(&p) {
            return p;
        }
    }
    unreachable!()
}

/// Rename, or move within a drive; fails if the destination exists. Check and rename are one system call with no gap between.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    // When only the case changes, the destination that "exists" is the file itself, so go through a temporary name.
    let case_only = from != to
        && from.parent() == to.parent()
        && lower(from.file_name()) == lower(to.file_name())
        && same_file::is_same_file(from, to).unwrap_or(false);
    if case_only {
        let mid = free_name(&with_suffix(from, ".jfiles-tmp"));
        rename_raw(from, &mid)?;
        return rename_raw(&mid, to).inspect_err(|_| {
            let _ = rename_raw(&mid, from);
        });
    }
    rename_raw(from, to)
}

fn lower(n: Option<&OsStr>) -> String {
    n.map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
}

pub fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut n = p.file_name().unwrap_or_default().to_os_string();
    n.push(suffix);
    p.with_file_name(n)
}

#[cfg(windows)]
pub fn wide(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let raw: Vec<u16> = abs.as_os_str().encode_wide().collect();
    let text = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let mut out = if raw.starts_with(&text(r"\\?\")) || raw.starts_with(&text(r"\\.\")) {
        raw
    } else if raw.starts_with(&text(r"\\")) {
        [text(r"\\?\UNC\"), raw[2..].to_vec()].concat()
    } else {
        [text(r"\\?\"), raw].concat()
    };
    out.push(0);
    out
}

#[cfg(windows)]
fn win_err(e: windows::core::Error) -> io::Error {
    // The low 16 bits of HRESULT_FROM_WIN32 are the original error code
    io::Error::from_raw_os_error(e.code().0 & 0xFFFF)
}

#[cfg(windows)]
fn rename_raw(from: &Path, to: &Path) -> io::Result<()> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS};
    let (a, b) = (wide(from), wide(to));
    unsafe { MoveFileExW(PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr()), MOVE_FILE_FLAGS(0)) }.map_err(win_err)
}

#[cfg(unix)]
fn rename_raw(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(io::Error::other);
    let (a, b) = (c(from)?, c(to)?);
    #[cfg(target_os = "macos")]
    let r = unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_EXCL) };
    #[cfg(target_os = "linux")]
    let r = unsafe {
        libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), 1u32) as i32
    };
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let r = {
        let _ = (&a, &b);
        -2
    };
    if r == 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    let unsupported = r == -2 || matches!(e.raw_os_error(), Some(libc::EINVAL) | Some(libc::ENOSYS) | Some(libc::ENOTSUP));
    if !unsupported {
        return Err(e);
    }
    // Some network drives do not support the "do not replace" flag; fall back to checking first
    if exists(to) {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

/// Copy one file's contents to `to` (which must not exist yet). `tick` gets the bytes so far for this file and stops the copy by returning false.
#[cfg(windows)]
pub fn copy_data(from: &Path, to: &Path, tick: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::*;
    unsafe extern "system" fn cb(
        _total: i64, done: i64, _: i64, _: i64, _: u32, _: LPPROGRESS_ROUTINE_CALLBACK_REASON,
        _: HANDLE, _: HANDLE, data: *const core::ffi::c_void,
    ) -> COPYPROGRESSROUTINE_PROGRESS {
        let tick = unsafe { &mut *(data as *mut &mut dyn FnMut(u64) -> bool) };
        if tick(done as u64) { PROGRESS_CONTINUE } else { PROGRESS_CANCEL }
    }
    let (a, b) = (wide(from), wide(to));
    let mut tick = tick;
    unsafe {
        CopyFileExW(
            PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr()), Some(cb),
            Some(&mut tick as *mut &mut dyn FnMut(u64) -> bool as *const _),
            None, COPY_FILE_FAIL_IF_EXISTS,
        )
    }
    .map_err(win_err)
}

/// std::fs::copy uses an APFS clone on macOS (instant on the same volume) and copy_file_range on Linux.
/// Large files use our own loop, so progress can be shown and the copy stopped.
#[cfg(unix)]
pub fn copy_data(from: &Path, to: &Path, tick: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
    use std::io::{Read, Write};
    use std::os::unix::fs::MetadataExt;
    let m = fs::metadata(from)?;
    let same_disk = to.parent().and_then(|d| fs::metadata(d).ok()).is_some_and(|d| d.dev() == m.dev());
    if (cfg!(target_os = "macos") && same_disk) || m.len() < 64 << 20 {
        if exists(to) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        fs::copy(from, to)?;
    } else {
        let mut r = fs::File::open(from)?;
        let mut w = fs::OpenOptions::new().write(true).create_new(true).open(to)?;
        let mut buf = vec![0u8; 4 << 20];
        let mut done = 0u64;
        loop {
            let n = r.read(&mut buf)?;
            if n == 0 {
                break;
            }
            w.write_all(&buf[..n])?;
            done += n as u64;
            if !tick(done) {
                return Err(io::ErrorKind::Interrupted.into());
            }
        }
        fs::set_permissions(to, m.permissions())?;
    }
    let f = fs::File::options().write(true).open(to).or_else(|_| fs::File::open(to))?;
    let _ = f.set_modified(m.modified()?);
    tick(m.len());
    Ok(())
}

/// Network drives: scan with fewer threads, and do not expect change events.
#[cfg(windows)]
pub fn is_network(p: &Path) -> bool {
    use std::path::{Component, Prefix};
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    match p.components().next() {
        Some(Component::Prefix(x)) => match x.kind() {
            Prefix::UNC(..) | Prefix::VerbatimUNC(..) => true,
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => {
                let root = [d as u16, b':' as u16, b'\\' as u16, 0];
                unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == 4 }
            }
            _ => false,
        },
        _ => false,
    }
}
#[cfg(target_os = "macos")]
pub fn is_network(p: &Path) -> bool {
    p.starts_with("/Volumes")
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn is_network(p: &Path) -> bool {
    p.starts_with("/mnt") || p.starts_with("/media")
}

pub struct Drive {
    pub path: PathBuf,
    pub label: String,
    pub total: u64,
    pub free: u64,
}

#[cfg(windows)]
pub fn free_space(p: &Path) -> Option<(u64, u64)> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let w = wide(p);
    let (mut free, mut total) = (0u64, 0u64);
    unsafe { GetDiskFreeSpaceExW(PCWSTR(w.as_ptr()), Some(&mut free), Some(&mut total), None) }.ok()?;
    Some((total, free))
}
#[cfg(unix)]
pub fn free_space(p: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let unit = s.f_frsize as u64;
    Some((s.f_blocks as u64 * unit, s.f_bavail as u64 * unit))
}

/// The drives. Asking an offline network drive for its size can hang for a long time, so only call this in the background.
#[cfg(windows)]
pub fn drives() -> Vec<Drive> {
    use windows::Win32::Storage::FileSystem::GetLogicalDrives;
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| {
            let letter = (b'A' + i) as char;
            let path = PathBuf::from(format!("{letter}:\\"));
            let (total, free) = free_space(&path).unwrap_or((0, 0));
            Drive { label: format!("{letter}:"), path, total, free }
        })
        .collect()
}
#[cfg(unix)]
pub fn drives() -> Vec<Drive> {
    let mut paths = vec![PathBuf::from("/")];
    for base in ["/Volumes", "/mnt", "/media"] {
        if let Ok(rd) = fs::read_dir(base) {
            paths.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_dir() && !p.is_symlink()));
        }
    }
    paths
        .into_iter()
        .map(|path| {
            let (total, free) = free_space(&path).unwrap_or((0, 0));
            let label = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or("/".into());
            Drive { label, path, total, free }
        })
        .collect()
}

/// Is `inner` inside `outer` (or the same)? Links and case are resolved first.
pub fn inside(inner: &Path, outer: &Path) -> bool {
    match (fs::canonicalize(inner), fs::canonicalize(outer)) {
        (Ok(i), Ok(o)) => i.starts_with(o),
        _ => inner.starts_with(outer),
    }
}

/// Only relative paths going down: no drive, no leading slash, no "..", and every part is a valid name.
pub fn safe_relative(s: &str) -> Result<PathBuf, String> {
    let s = s.replace('\\', "/");
    if s.starts_with('/') || Path::new(&s).is_absolute() {
        return Err(tr!("Only paths inside this folder are allowed").into());
    }
    let mut out = PathBuf::new();
    for part in s.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." {
            return Err(tr!("Cannot leave this folder").into());
        }
        check_name(part)?;
        out.push(part);
    }
    Ok(out)
}
