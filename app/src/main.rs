#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod app;
mod assist;
mod home;
#[cfg(feature = "drive")]
mod drive;
mod list;
mod os;
mod side;
mod tab;
mod views;

use eframe::egui::{self, Color32, FontId, TextStyle};

pub const TITLE: &str = "JFiles";

fn main() -> eframe::Result {
    let began = std::time::Instant::now();
    let args: Vec<std::path::PathBuf> = std::env::args_os().skip(1).map(Into::into).filter(|p: &std::path::PathBuf| p.is_dir()).collect();
    let opt = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title(TITLE).with_inner_size([1360.0, 820.0]).with_min_inner_size([720.0, 420.0]).with_drag_and_drop(true).with_icon(icon()),
        // In the list Ctrl+C/V mean files, not text, so we dispatch them ourselves (see App::raw_input_hook)
        clipboard_shortcuts: false,
        ..Default::default()
    };
    // Automated tests run off-screen so they do not disturb whoever is using the computer (macOS does not repaint off-screen windows, set JFILES_ONSCREEN there)
    #[cfg(feature = "drive")]
    let opt = eframe::NativeOptions { viewport: opt.viewport.clone().with_position([if std::env::var_os("JFILES_ONSCREEN").is_some() { 60.0 } else { -4000.0 }, 60.0]).with_active(false).with_taskbar(false), ..opt };
    eframe::run_native(TITLE, opt, Box::new(move |cc| {
        look(&cc.egui_ctx);
        Ok(Box::new(app::App::new(&cc.egui_ctx, args, began)))
    }))
}

fn icon() -> egui::IconData {
    let mut px = vec![0u8; 32 * 32 * 4];
    for y in 0..32usize {
        for x in 0..32usize {
            let tab = (5..11).contains(&y) && (2..15).contains(&x);
            let body = (9..27).contains(&y) && (2..30).contains(&x);
            if tab || body {
                let c = if body && y > 12 { [92, 156, 245, 255] } else { [58, 116, 204, 255] };
                px[(y * 32 + x) * 4..][..4].copy_from_slice(&c);
            }
        }
    }
    egui::IconData { rgba: px, width: 32, height: 32 }
}

fn look(ctx: &egui::Context) {
    ctx.all_styles_mut(|s| {
        for (k, size) in [(TextStyle::Body, 14.0), (TextStyle::Button, 14.0), (TextStyle::Small, 12.0), (TextStyle::Heading, 17.0)] {
            s.text_styles.insert(k, FontId::proportional(size));
        }
        s.text_styles.insert(TextStyle::Monospace, FontId::monospace(12.5));
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.spacing.button_padding = egui::vec2(8.0, 3.0);
        s.interaction.selectable_labels = false;
        s.animation_time = 0.06;
    });
    ctx.style_mut_of(egui::Theme::Light, |s| {
        s.visuals.panel_fill = Color32::from_rgb(246, 247, 249);
        s.visuals.extreme_bg_color = Color32::WHITE;
        s.visuals.selection.bg_fill = Color32::from_rgb(205, 225, 252);
        s.visuals.selection.stroke.color = Color32::from_rgb(16, 60, 130);
        s.visuals.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(32, 36, 42);
        s.visuals.widgets.inactive.fg_stroke.color = Color32::from_rgb(40, 45, 52);
    });
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        s.visuals.panel_fill = Color32::from_rgb(30, 32, 36);
        s.visuals.extreme_bg_color = Color32::from_rgb(22, 24, 27);
        s.visuals.selection.bg_fill = Color32::from_rgb(38, 79, 135);
        s.visuals.selection.stroke.color = Color32::from_rgb(225, 236, 252);
        s.visuals.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(214, 218, 224);
        s.visuals.widgets.inactive.fg_stroke.color = Color32::from_rgb(205, 210, 217);
    });
}
