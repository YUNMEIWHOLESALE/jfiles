//! For tests (`--features drive`, not in releases): feeds mouse and keyboard events from a script and takes its own screenshots.
//! Usage: JFILES_DRIVE=script. One step per line: click x y | rclick x y | dbl x y | down x y | move x y | up | key Ctrl+A | text words | wait ms | shot file | quit
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct Drive {
    steps: VecDeque<String>,
    pos: Pos2,
    until: Instant,
    mods: Modifiers,
    shot: Arc<AtomicBool>,
}

impl Drive {
    pub fn load() -> Option<Drive> {
        let s = std::fs::read_to_string(std::env::var_os("JFILES_DRIVE")?).ok()?;
        let steps = s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
        Some(Drive { steps, pos: Pos2::ZERO, until: Instant::now() + Duration::from_millis(900), mods: Modifiers::NONE, shot: Arc::default() })
    }

    fn button(&self, button: PointerButton, pressed: bool) -> Event {
        Event::PointerButton { pos: self.pos, button, pressed, modifiers: self.mods }
    }

    pub fn feed(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        raw.focused = true;
        // The real mouse may happen to pass over; ignore it while testing
        raw.events.retain(|e| !matches!(e, Event::PointerMoved(_) | Event::PointerGone | Event::PointerButton { .. }));
        if Instant::now() < self.until || self.shot.load(Relaxed) {
            return;
        }
        let Some(s) = self.steps.pop_front() else { return };
        self.until = Instant::now() + Duration::from_millis(40);
        let (op, rest) = s.split_once(' ').unwrap_or((&s, ""));
        let n: Vec<f32> = rest.split(' ').filter_map(|x| x.parse().ok()).collect();
        if n.len() >= 2 && op != "wait" {
            self.pos = Pos2::new(n[0], n[1]);
            raw.events.push(Event::PointerMoved(self.pos));
        }
        let mut tap = |b, times: usize| {
            for _ in 0..times {
                raw.events.push(self.button(b, true));
                raw.events.push(self.button(b, false));
            }
        };
        match op {
            // Move there one frame before pressing, like a person does
            "click" => self.steps.push_front("tap".into()),
            "tap" => tap(PointerButton::Primary, 1),
            "dbl" => self.steps.push_front("tap2".into()),
            "tap2" => tap(PointerButton::Primary, 2),
            "rclick" => self.steps.push_front("rtap".into()),
            "rtap" => tap(PointerButton::Secondary, 1),
            "down" => raw.events.push(self.button(PointerButton::Primary, true)),
            "up" => raw.events.push(self.button(PointerButton::Primary, false)),
            "hold" => {
                self.mods = Modifiers { ctrl: rest.contains("Ctrl"), command: rest.contains("Ctrl"), shift: rest.contains("Shift"), ..Default::default() };
                raw.events.push(Event::ModifiersChanged(self.mods));
            }
            "text" => raw.events.push(Event::Text(rest.into())),
            "key" => {
                let mut m = Modifiers::NONE;
                let mut k = Key::Escape;
                for p in rest.split('+') {
                    match p {
                        "Ctrl" => (m.ctrl, m.command) = (true, true),
                        "Shift" => m.shift = true,
                        "Alt" => m.alt = true,
                        x => k = Key::from_name(x).unwrap_or_else(|| panic!("unknown key {x}")),
                    }
                }
                raw.events.push(Event::ModifiersChanged(m));
                for pressed in [true, false] {
                    raw.events.push(Event::Key { key: k, physical_key: None, pressed, repeat: false, modifiers: m });
                }
                raw.events.push(Event::ModifiersChanged(self.mods));
            }
            "wait" => self.until = Instant::now() + Duration::from_millis(n.first().copied().unwrap_or(300.0) as u64),
            "shot" => {
                let (name, busy) = (rest.to_string(), self.shot.clone());
                busy.store(true, Relaxed);
                ctx.request_screenshot(move |image| {
                    let [w, h] = image.resolution();
                    let px: Vec<u8> = image.pixels().iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect();
                    let _ = image::save_buffer(name, &px, w as u32, h as u32, image::ColorType::Rgb8);
                    busy.store(false, Relaxed);
                });
            }
            "dark" => ctx.set_theme(egui::Theme::Dark),
            "quit" => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            _ => {}
        }
    }
}
