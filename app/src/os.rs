//! Odds and ends that talk to the system: file clipboard, dragging to other programs, terminal, fonts.
use eframe::egui;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn clip_files() -> Vec<PathBuf> {
    arboard::Clipboard::new().and_then(|mut c| c.get().file_list()).unwrap_or_default()
}
pub fn set_clip_files(v: &[PathBuf]) -> bool {
    arboard::Clipboard::new().and_then(|mut c| c.set().file_list(v)).is_ok()
}
pub fn clip_text() -> Option<String> {
    arboard::Clipboard::new().and_then(|mut c| c.get_text()).ok()
}
pub fn set_clip_text(s: String) {
    let _ = arboard::Clipboard::new().and_then(|mut c| c.set_text(s));
}

/// Hand files to another program. Returns only after the mouse is released. Copy only, so the other program cannot take the original.
#[cfg(any(windows, target_os = "macos"))]
pub fn drag_out(frame: &eframe::Frame, files: Vec<PathBuf>) {
    let files: Vec<PathBuf> = files.into_iter().filter(|p| p.exists()).collect();
    if files.is_empty() {
        return;
    }
    let opt = drag::Options { mode: drag::DragMode::Copy, ..Default::default() };
    let _ = drag::start_drag(frame, drag::DragItem::Files(files), drag::Image::Raw(badge()), |_, _| {}, opt);
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn drag_out(_: &eframe::Frame, _: Vec<PathBuf>) {}

/// The small label that follows the pointer while dragging.
#[cfg(any(windows, target_os = "macos"))]
fn badge() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(24, 28, image::Rgba([70, 130, 220, 200]));
    let mut out = std::io::Cursor::new(Vec::new());
    let _ = img.write_to(&mut out, image::ImageFormat::Png);
    out.into_inner()
}

/// When something is dragged in from outside, the window gets no mouse position and has to ask the system. Returns pixels inside the window.
#[cfg(windows)]
pub fn cursor_in_window(title: &str) -> Option<(f32, f32)> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetCursorPos};
    unsafe {
        let mut p = POINT::default();
        GetCursorPos(&mut p).ok()?;
        let w = FindWindowW(PCWSTR::null(), &HSTRING::from(title)).ok()?;
        ScreenToClient(w, &mut p).as_bool().then_some((p.x as f32, p.y as f32))
    }
}
#[cfg(not(windows))]
pub fn cursor_in_window(_: &str) -> Option<(f32, f32)> {
    None
}

pub fn terminal(dir: &Path) {
    #[cfg(windows)]
    if Command::new("wt.exe").arg("-d").arg(dir).spawn().is_err() {
        let _ = Command::new("cmd.exe").args(["/c", "start", "powershell.exe"]).current_dir(dir).spawn();
    }
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").args(["-a", "Terminal"]).arg(dir).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    for t in ["x-terminal-emulator", "gnome-terminal", "konsole", "xterm"] {
        if Command::new(t).current_dir(dir).spawn().is_ok() {
            break;
        }
    }
}

pub fn vscode(p: &Path) -> bool {
    #[cfg(windows)]
    {
        let dirs = [jfiles_core::home().join("AppData/Local/Programs/Microsoft VS Code/Code.exe"), PathBuf::from("C:/Program Files/Microsoft VS Code/Code.exe")];
        dirs.iter().find(|c| c.exists()).is_some_and(|c| Command::new(c).arg(p).spawn().is_ok())
    }
    #[cfg(target_os = "macos")]
    return Command::new("open").args(["-a", "Visual Studio Code"]).arg(p).spawn().is_ok();
    #[cfg(not(any(windows, target_os = "macos")))]
    return Command::new("code").arg(p).spawn().is_ok();
}

/// Point at this file in the system's own file manager.
pub fn reveal(p: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", p.display())).spawn();
    }
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg("-R").arg(p).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = open::that_detached(p.parent().unwrap_or(p));
}

/// Fonts per language on this system: (language, file, index inside the file). With several for one language, the first one found is used.
const FONTS: &[(&str, &str, u32)] = if cfg!(windows) {
    &[
        ("en", "C:/Windows/Fonts/segoeui.ttf", 0),
        ("zh-TW", "C:/Windows/Fonts/msjh.ttc", 0),
        ("zh-TW", "C:/Windows/Fonts/mingliu.ttc", 0),
        ("zh-CN", "C:/Windows/Fonts/msyh.ttc", 0),
        ("ja", "C:/Windows/Fonts/meiryo.ttc", 0),
        ("ja", "C:/Windows/Fonts/YuGothM.ttc", 0),
        ("ko", "C:/Windows/Fonts/malgun.ttf", 0),
    ]
} else if cfg!(target_os = "macos") {
    &[
        ("en", "/System/Library/Fonts/Helvetica.ttc", 0),
        ("zh-TW", "/System/Library/Fonts/PingFang.ttc", 0),
        ("zh-TW", "/System/Library/Fonts/STHeiti Light.ttc", 0),
        ("zh-CN", "/System/Library/Fonts/Hiragino Sans GB.ttc", 0),
        ("ja", "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc", 0),
        ("ko", "/System/Library/Fonts/AppleSDGothicNeo.ttc", 0),
    ]
} else {
    // One Noto CJK file holds Japanese, Korean, Simplified and Traditional Chinese, in that order
    &[
        ("zh-TW", "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 3),
        ("zh-TW", "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 3),
        ("zh-TW", "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc", 3),
        ("zh-TW", "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc", 0),
        ("zh-CN", "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 2),
        ("zh-CN", "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 2),
        ("zh-CN", "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc", 2),
        ("ja", "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 0),
        ("ja", "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 0),
        ("ja", "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc", 0),
        ("ko", "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 1),
        ("ko", "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 1),
        ("ko", "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc", 1),
    ]
};

/// The current language's font comes first and the others follow, because file names can be in any script.
/// Memory-mapped, so of a font of many megabytes only the parts used are really loaded.
pub fn fonts(ctx: &egui::Context) {
    let now = jfiles_core::lang::code();
    let now = if now == "es" { "en" } else { now };
    let mut order = vec![now];
    order.extend(["en", "zh-TW", "zh-CN", "ja", "ko"].into_iter().filter(|l| *l != now));
    let mut f = egui::FontDefinitions::default();
    let mut at = 0;
    for lang in order {
        let found = FONTS.iter().filter(|x| x.0 == lang).find_map(|(_, path, index)| {
            let file = std::fs::File::open(path).ok()?;
            // System font files are not truncated while we run
            let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
            // Yu Gothic sits too high in its line
            let y_offset_factor = if path.contains("YuGoth") { 0.14 } else { 0.0 };
            let tweak = egui::FontTweak { y_offset_factor, ..Default::default() };
            Some(egui::FontData { index: *index, tweak, ..egui::FontData::from_static(Box::leak(Box::new(map))) })
        });
        let Some(data) = found else { continue };
        // The built-in Latin font is only a fallback; the letters in a CJK font match it better
        f.font_data.insert(lang.into(), std::sync::Arc::new(data));
        f.families.entry(egui::FontFamily::Proportional).or_default().insert(at, lang.into());
        f.families.entry(egui::FontFamily::Monospace).or_default().push(lang.into());
        at += 1;
    }
    ctx.set_fonts(f);
}

#[cfg(test)]
mod tests {
    /// Touches the clipboard, so it does not run by default; use `--ignored` inside a separate window station.
    #[test]
    #[ignore]
    fn files_round_trip_through_the_clipboard() {
        let t = tempfile::tempdir().unwrap();
        let v: Vec<_> = ["中文 檔.txt", "b.txt"].iter().map(|n| t.path().join(n)).collect();
        v.iter().for_each(|p| std::fs::write(p, "x").unwrap());
        assert!(super::set_clip_files(&v));
        let got: Vec<_> = super::clip_files().iter().map(|p| p.canonicalize().unwrap()).collect();
        assert_eq!(got, v.iter().map(|p| p.canonicalize().unwrap()).collect::<Vec<_>>());
    }
}
