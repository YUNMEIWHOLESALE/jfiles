//! Put things in the system recycle bin and remember where they landed, so undo can find them.
//!
//! Written here instead of using the `trash` crate, which was archived on 2026-12-13 and gets no security fixes; deleting is the last place where anything may go wrong.
//! The rule: where the system would delete permanently (network drives, larger than the bin allows), use `_JFiles_Trash` on the same drive instead.
//! Tested 2026-12-31: for a file above the limit, Windows still says "goes to the recycle bin" in PreDeleteItem and then deletes it permanently,
//! without a warning. So the size must be checked here; that flag alone cannot be trusted.
use crate::tr;
use crate::{fsx, when};
use std::path::{Path, PathBuf};

pub const SHELF: &str = "_JFiles_Trash";
/// The name used before 2027; still recognized when undoing old records
const OLD_SHELF: &str = "_JFiles\u{56de}\u{6536}";

pub struct Gone {
    pub from: PathBuf,
    /// Where it is now; undo moves it back.
    pub now: PathBuf,
    /// No system recycle bin available, so it is kept in `_JFiles_Trash` on the same drive.
    pub shelved: bool,
}

/// Report results one by one. One failure never affects the rest and never falls back to permanent deletion.
pub fn recycle(items: &[PathBuf], each: &mut dyn FnMut(Result<Gone, (PathBuf, String)>)) {
    let mut rest = Vec::new();
    #[cfg(windows)]
    let mut room = win::Room::default();
    for p in items {
        #[cfg(windows)]
        let full = fsx::exists(p) && !fsx::is_network(p) && !room.fits(p);
        #[cfg(not(windows))]
        let full = false;
        if !fsx::exists(p) {
            each(Err((p.clone(), tr!("The file is no longer there").into())));
        } else if p.parent().is_none() || p.file_name().is_none() {
            each(Err((p.clone(), tr!("This is the top of a drive and cannot be deleted").into())));
        } else if full || fsx::is_network(p) {
            each(shelve(p));
        } else {
            rest.push(p.clone());
        }
    }
    if !rest.is_empty() {
        system(&rest, each);
    }
}

fn shelve(p: &Path) -> Result<Gone, (PathBuf, String)> {
    let fail = |e: String| (p.to_path_buf(), e);
    let root = volume_root(p).ok_or_else(|| fail(tr!("The top of this drive was not found").into()))?;
    let shelf = root.join(SHELF);
    if p.starts_with(&shelf) {
        return Err(fail(tr!("Already in {}. Use the system file manager to empty it.", SHELF)));
    }
    let dir = shelf.join(when::stamp());
    std::fs::create_dir_all(&dir).map_err(|e| fail(tr!("There is no recycle bin here, and {0} could not be created: {1}", SHELF, e)))?;
    let to = fsx::free_name(&dir.join(p.file_name().unwrap_or_default()));
    fsx::rename_new(p, &to).map_err(|e| fail(e.to_string()))?;
    Ok(Gone { from: p.to_path_buf(), now: to, shelved: true })
}

#[cfg(windows)]
pub fn volume_root(p: &Path) -> Option<PathBuf> {
    let mut c = p.components();
    let prefix = c.next()?;
    matches!(prefix, std::path::Component::Prefix(_)).then(|| {
        let mut s = prefix.as_os_str().to_os_string();
        s.push("\\");
        PathBuf::from(s)
    })
}
#[cfg(unix)]
pub fn volume_root(p: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let dev = |p: &Path| std::fs::symlink_metadata(p).ok().map(|m| m.dev());
    let mut root = p.parent()?.to_path_buf();
    let mine = dev(&root)?;
    while let Some(up) = root.parent() {
        if dev(up) != Some(mine) {
            break;
        }
        root = up.to_path_buf();
    }
    Some(root)
}

/// Move back from the recycle bin. If something is already there, leave it alone.
pub fn restore(from: &Path, now: &Path) -> Result<(), String> {
    if !fsx::exists(now) {
        return Err(tr!("“{}” is no longer in the recycle bin (it may have been emptied)", from.display()));
    }
    if fsx::exists(from) {
        return Err(tr!("“{}” already exists at the old place and was not overwritten", from.display()));
    }
    if let Some(dir) = from.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    fsx::rename_new(now, from).map_err(|e| e.to_string())?;
    if let Some(d) = now.parent().filter(|d| d.parent().is_some_and(|s| s.ends_with(SHELF) || s.ends_with(OLD_SHELF))) {
        let _ = std::fs::remove_dir(d); // Only succeeds when empty
    }
    forget_label(now);
    Ok(())
}

/// The recycle bin keeps a label for every item (old path, time); remove it once the item has moved out.
fn forget_label(now: &Path) {
    let Some(name) = now.file_name().map(|n| n.to_string_lossy().into_owned()) else { return };
    let in_bin = now.components().any(|c| c.as_os_str().eq_ignore_ascii_case("$Recycle.Bin"));
    if let (true, Some(id)) = (in_bin, name.strip_prefix("$R")) {
        let _ = std::fs::remove_file(now.with_file_name(format!("$I{id}")));
    }
    if let Some(files) = now.parent().filter(|d| d.ends_with("files")) {
        let _ = std::fs::remove_file(files.with_file_name("info").join(format!("{name}.trashinfo")));
    }
}

#[cfg(windows)]
fn system(items: &[PathBuf], each: &mut dyn FnMut(Result<Gone, (PathBuf, String)>)) {
    let mut left: Vec<PathBuf> = items.to_vec();
    // Stopping one item aborts the whole batch, so remove what was handled and send the rest again until none are left.
    while !left.is_empty() {
        let (seen, err) = match win::run(&left) {
            Ok(r) => r,
            Err(e) => {
                for p in left {
                    each(Err((p, e.clone())));
                }
                return;
            }
        };
        let before = left.len();
        for (p, r) in seen {
            left.retain(|q| q != &p);
            match r {
                win::Fate::Binned(now) => each(Ok(Gone { from: p, now, shelved: false })),
                win::Fate::Refused => each(shelve(&p)),
                win::Fate::Failed(e) => each(Err((p, e))),
                win::Fate::Lost => each(Err((p, tr!("The system did not say where it is in the recycle bin. Please check there.").into()))),
            }
        }
        if left.len() == before {
            for p in left {
                each(Err((p, err.clone())));
            }
            return;
        }
    }
}

#[cfg(windows)]
mod win {
    #![allow(non_snake_case)]
    use crate::tr;
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;
    use windows::core::{implement, Ref, Result, HRESULT, PCWSTR};
    use windows::Win32::Foundation::E_ABORT;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;

    pub enum Fate {
        Binned(PathBuf),
        Refused,
        Failed(String),
        Lost,
    }
    type Seen = Vec<(PathBuf, Fate)>;

    #[implement(IFileOperationProgressSink)]
    struct Sink {
        /// The system may report 8.3 short names that cannot be matched, so each item gets its own sink that remembers which it is
        me: PathBuf,
        seen: Rc<RefCell<Seen>>,
    }

    fn path_of(i: Ref<IShellItem>) -> Option<PathBuf> {
        let i = i.ok().ok()?;
        unsafe {
            let s = i.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let out = s.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(s.0 as *const _));
            out
        }
    }

    impl IFileOperationProgressSink_Impl for Sink_Impl {
        fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> Result<()> {
            if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
                self.seen.borrow_mut().push((self.me.clone(), Fate::Refused));
                return Err(E_ABORT.into());
            }
            Ok(())
        }
        fn PostDeleteItem(&self, _: u32, _: Ref<IShellItem>, hr: HRESULT, new: Ref<IShellItem>) -> Result<()> {
            if self.seen.borrow().iter().any(|s| s.0 == self.me) {
                return Ok(()); // Already told to stop
            }
            let fate = if hr.is_err() {
                Fate::Failed(windows::core::Error::from(hr).message())
            } else {
                path_of(new).map(Fate::Binned).unwrap_or(Fate::Lost)
            };
            self.seen.borrow_mut().push((self.me.clone(), fate));
            Ok(())
        }
        fn StartOperations(&self) -> Result<()> { Ok(()) }
        fn FinishOperations(&self, _: HRESULT) -> Result<()> { Ok(()) }
        fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
        fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
        fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
        fn PostMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
        fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
        fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
        fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
        fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
        fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> { Ok(()) }
        fn ResetTimer(&self) -> Result<()> { Ok(()) }
        fn PauseTimer(&self) -> Result<()> { Ok(()) }
        fn ResumeTimer(&self) -> Result<()> { Ok(()) }
    }

    /// How much each drive's recycle bin can still take
    #[derive(Default)]
    pub struct Room(pub std::collections::HashMap<PathBuf, u64>);

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        std::os::windows::ffi::OsStrExt::encode_wide(s).chain([0]).collect()
    }

    /// The limit set in "Recycle Bin → Properties"; "delete immediately" counts as 0.
    pub fn capacity(root: &std::path::Path) -> Option<u64> {
        use windows::core::w;
        use windows::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;
        use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
        let mut vol = [0u16; 64];
        unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(wide(root.as_os_str()).as_ptr()), &mut vol) }.ok()?;
        let vol = String::from_utf16_lossy(&vol);
        let guid = &vol[vol.find('{')?..=vol.find('}')?];
        let key = wide(format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{guid}").as_ref());
        let get = |name: PCWSTR| {
            let (mut v, mut n) = (0u32, 4u32);
            let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut _), Some(&mut n)) };
            r.is_ok().then_some(v)
        };
        if get(w!("NukeOnDelete")) == Some(1) {
            return Some(0);
        }
        get(w!("MaxCapacity")).map(|mb| (mb as u64) << 20)
    }

    pub fn used(root: &std::path::Path) -> Option<u64> {
        let mut info = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
        unsafe { SHQueryRecycleBinW(PCWSTR(wide(root.as_os_str()).as_ptr()), &mut info) }.ok()?;
        Some(info.i64Size as u64)
    }

    pub fn run(items: &[PathBuf]) -> std::result::Result<(Seen, String), String> {
        unsafe {
            let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            let out = inner(items).map_err(|e| e.message());
            if init.is_ok() {
                CoUninitialize();
            }
            out
        }
    }

    unsafe fn inner(items: &[PathBuf]) -> Result<(Seen, String)> {
        let seen: Rc<RefCell<Seen>> = Rc::default();
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        // WANTNUKEWARNING: if our size check is ever wrong, a question from the system is better than silent loss
        op.SetOperationFlags(FOF_NO_UI | FOF_ALLOWUNDO | FOF_WANTNUKEWARNING | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE)?;
        let mut queued = false;
        for p in items {
            let w = wide(p.as_os_str());
            let item: Result<IShellItem> = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None);
            let sink: IFileOperationProgressSink = Sink { me: p.clone(), seen: seen.clone() }.into();
            match item.and_then(|i| op.DeleteItem(&i, &sink)) {
                Ok(()) => queued = true,
                Err(e) => seen.borrow_mut().push((p.clone(), Fate::Failed(e.message()))),
            }
        }
        let mut err = String::from(tr!("The system stopped the deletion. The files are unchanged."));
        if queued {
            if let Err(e) = op.PerformOperations() {
                err = e.message();
            }
        }
        drop(op);
        let got = std::mem::take(&mut *seen.borrow_mut());
        Ok((got, err))
    }
}

#[cfg(windows)]
impl win::Room {
    /// Does it fit? It also must not push out what is already there: when the bin is full, Windows permanently deletes the oldest items.
    fn fits(&mut self, p: &Path) -> bool {
        let Some(root) = volume_root(p) else { return false };
        let left = self.0.entry(root.clone()).or_insert_with(|| {
            let cap = win::capacity(&root).unwrap_or_else(|| fsx::free_space(&root).map_or(0, |(total, _)| total / 20));
            cap.saturating_sub(win::used(&root).unwrap_or(cap))
        });
        match weigh(p, *left) {
            Some(n) => {
                *left -= n;
                true
            }
            None => false,
        }
    }
}

/// How large it is; stops counting and returns None above `max`.
#[cfg(windows)]
fn weigh(p: &Path, max: u64) -> Option<u64> {
    let m = std::fs::symlink_metadata(p).ok()?;
    let mut n = m.len();
    if m.is_dir() {
        n = 0;
        for e in std::fs::read_dir(p).ok()? {
            n += weigh(&e.ok()?.path(), max.checked_sub(n)?)?;
        }
    }
    (n <= max).then_some(n)
}

/// How much the recycle bin holds (bytes, items).
#[cfg(windows)]
pub fn bin_size() -> Option<(u64, u64)> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};
    let mut info = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) }.ok()?;
    Some((info.i64Size as u64, info.i64NumItems as u64))
}
#[cfg(not(windows))]
pub fn bin_size() -> Option<(u64, u64)> {
    None
}

/// Open the system recycle bin; emptying it is decided there, by a person.
pub fn open_bin() {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer.exe").arg("shell:RecycleBinFolder").spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(crate::home().join(".Trash")).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg("trash:///").spawn();
}

#[cfg(target_os = "macos")]
fn system(items: &[PathBuf], each: &mut dyn FnMut(Result<Gone, (PathBuf, String)>)) {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let fm = NSFileManager::defaultManager();
    for p in items {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
        let mut landed = None;
        let r = fm.trashItemAtURL_resultingItemURL_error(&url, Some(&mut landed));
        each(match (r, landed.and_then(|u| u.path())) {
            (Ok(()), Some(now)) => Ok(Gone { from: p.clone(), now: PathBuf::from(now.to_string()), shelved: false }),
            (Ok(()), None) => Err((p.clone(), tr!("The system did not say where it is in the Trash. Please check there.").into())),
            (Err(_), _) if fsx::exists(p) => shelve(p),
            (Err(e), _) => Err((p.clone(), e.localizedDescription().to_string())),
        });
    }
}

/// Linux: follows the freedesktop.org Trash spec. Same drive as home uses the home trash, other drives use the one at their top.
#[cfg(all(unix, not(target_os = "macos")))]
fn system(items: &[PathBuf], each: &mut dyn FnMut(Result<Gone, (PathBuf, String)>)) {
    use std::io::Write;
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
    let dev = |p: &Path| std::fs::symlink_metadata(p).ok().map(|m| m.dev());
    let base: PathBuf = std::env::var_os("XDG_DATA_HOME").map(Into::into).unwrap_or(crate::home().join(".local/share"));
    let _ = std::fs::create_dir_all(&base);
    for p in items {
        let p = std::path::absolute(p).unwrap_or(p.clone());
        let r = (|| -> Result<Gone, String> {
            let trash = if dev(&base).is_some() && dev(&base) == dev(&p) {
                base.join("Trash")
            } else {
                let root = volume_root(&p).ok_or(tr!("The top of this drive was not found"))?;
                root.join(format!(".Trash-{}", unsafe { libc::getuid() }))
            };
            let (files, info) = (trash.join("files"), trash.join("info"));
            std::fs::create_dir_all(&files).and_then(|_| std::fs::create_dir_all(&info)).map_err(|e| e.to_string())?;
            let now = fsx::free_name(&files.join(p.file_name().unwrap_or_default()));
            let label = info.join(format!("{}.trashinfo", now.file_name().unwrap_or_default().to_string_lossy()));
            let esc: String = p.as_os_str().as_bytes().iter().map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => (*b as char).to_string(),
                b => format!("%{b:02X}"),
            }).collect();
            let date = when::show(when::now()).replace(' ', "T") + ":00";
            std::fs::File::create(&label)
                .and_then(|mut f| write!(f, "[Trash Info]\nPath={esc}\nDeletionDate={date}\n"))
                .map_err(|e| e.to_string())?;
            fsx::rename_new(&p, &now).map_err(|e| {
                let _ = std::fs::remove_file(&label);
                e.to_string()
            })?;
            Ok(Gone { from: p.clone(), now, shelved: false })
        })();
        each(match r {
            Ok(g) => Ok(g),
            Err(_) if fsx::exists(&p) => shelve(&p),
            Err(e) => Err((p, e)),
        });
    }
}
