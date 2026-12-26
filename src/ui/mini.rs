//! Small floating monitors. Each has its own settings and can sit anywhere.
use super::*;
use crate::{config, MiniItem, MiniWindow};

pub struct Mini {
    w: MiniWindow,
    cfg: config::Mini,
    n: u32,
}

pub const CHOICES: [&str; 14] = ["cpu.usage", "cpu.temp", "cpu.freq", "gpu.usage", "gpu.temp", "gpu.vram", "gpu.power", "gpu.fan", "mem.usage", "disk.sys.util", "disk.sys.read", "disk.sys.write", "net.down", "net.up"];

pub fn short(id: &str) -> &'static str {
    match id {
        "cpu.usage" => "CPU",
        "cpu.temp" => "CPU temperature",
        "cpu.freq" => "CPU speed",
        "gpu.usage" => "GPU",
        "gpu.temp" => "GPU temperature",
        "gpu.vram" => "GPU memory",
        "gpu.power" => "GPU power",
        "gpu.fan" => "GPU fan",
        "mem.usage" => "Memory",
        "disk.sys.util" => "Disk",
        "disk.sys.read" => "Disk read",
        "disk.sys.write" => "Disk write",
        "net.down" => "Download",
        _ => "Upload",
    }
}

fn choices() -> Vec<&'static str> {
    view::read(|v| CHOICES.into_iter().filter(|c| v.store.infos().is_empty() || v.store.info(c).is_some_and(|i| i.missing.is_none())).collect())
}

impl Mini {
    pub fn tick(&self) {
        let a = self.w.global::<Api>();
        a.set_tick(a.get_tick() + 1);
    }
    pub fn theme(&self, c: &Config, dark: bool) {
        super::theme(&self.w.global::<Theme>(), c, dark);
    }
    fn show(&self, c: &Config, st: &State) {
        let w = &self.w;
        w.set_vertical(self.cfg.vertical);
        w.set_graphs(self.cfg.graphs);
        w.set_borderless(self.cfg.borderless);
        w.set_top(self.cfg.on_top);
        w.set_fs(self.cfg.font);
        let ch = choices();
        w.set_items(model(self.cfg.metrics.iter().filter(|m| ch.contains(&m.as_str())).map(|m| MiniItem { name: short(m).into(), metric: m.into(), src: format!("{m}|60|||").into(), color: color(&c.color(st.color_key(m))) }).collect()));
        w.set_shown(model(ch.iter().map(|c| self.cfg.metrics.iter().any(|m| m == c)).collect()));
        w.set_choices(strings(ch.iter().map(|c| short(c))));
    }
}

impl State {
    pub fn open_mini(&mut self, cfg: config::Mini) {
        if self.minis.len() >= 16 {
            return self.toast("Sixteen mini monitors are open already.");
        }
        let w = match MiniWindow::new() {
            Ok(w) => w,
            Err(e) => return self.toast(&format!("The mini monitor could not be opened: {e}")),
        };
        view::bind(&w.global::<Api>());
        let n = self.minis.iter().map(|m| m.n).max().unwrap_or(0) + 1;
        w.on_do(move |what| with(move |s| s.mini_do(n, &what)));
        w.on_metric(move |i| {
            with(move |s| {
                let Some(id) = choices().get(i as usize).copied() else { return };
                s.mini_edit(n, |m| {
                    if m.metrics.iter().any(|x| x == id) {
                        if m.metrics.len() > 1 {
                            m.metrics.retain(|x| x != id);
                        }
                    } else {
                        m.metrics.push(id.into());
                    }
                })
            })
        });
        w.window().on_close_requested(move || {
            with(move |s| s.mini_do(n, "close"));
            slint::CloseRequestResponse::KeepWindowShown
        });
        let m = Mini { w, cfg, n };
        m.theme(&self.cfg, self.dark());
        m.show(&self.cfg, self);
        let (h, size) = (m.w.as_weak(), slint::LogicalSize::new(m.cfg.w, m.cfg.h));
        self.minis.push(m);
        self.apply_background();
        self.keep_minis();
        slint::Timer::single_shot(Duration::ZERO, move || if let Some(w) = h.upgrade() {
            let _ = w.show();
            w.window().set_size(size);
        });
    }

    fn mini_edit(&mut self, n: u32, f: impl FnOnce(&mut config::Mini)) {
        if let Some(i) = self.minis.iter().position(|m| m.n == n) {
            f(&mut self.minis[i].cfg);
            self.minis[i].show(&self.cfg, self);
            self.keep_minis();
        }
    }

    pub fn show_minis(&self) {
        self.minis.iter().for_each(|m| m.show(&self.cfg, self));
    }

    fn mini_do(&mut self, n: u32, what: &str) {
        let Some(i) = self.minis.iter().position(|m| m.n == n) else { return };
        match what {
            "drag" => {
                self.minis[i].w.window().with_winit_window(|w| w.drag_window());
            }
            "resize" => {
                self.minis[i].w.window().with_winit_window(|w| w.drag_resize_window(winit::window::ResizeDirection::SouthEast));
            }
            "flip" => {
                let s = self.minis[i].w.window().size().to_logical(self.minis[i].w.window().scale_factor());
                let k = self.minis[i].cfg.metrics.len() as f32;
                let to = if self.minis[i].cfg.vertical { (s.width.min(170.0) * k, (s.height / k).max(44.0)) } else { ((s.width / k).max(200.0), s.height.max(44.0) * k) };
                self.minis[i].w.window().set_size(slint::LogicalSize::new(to.0, to.1));
                self.mini_edit(n, |m| m.vertical = !m.vertical);
            }
            "graphs" => self.mini_edit(n, |m| m.graphs = !m.graphs),
            "bigger" => self.mini_edit(n, |m| m.font = (m.font + 1.0).min(32.0)),
            "smaller" => self.mini_edit(n, |m| m.font = (m.font - 1.0).max(9.0)),
            "frame" => self.mini_edit(n, |m| m.borderless = !m.borderless),
            "top" => {
                self.mini_edit(n, |m| m.on_top = !m.on_top);
                if self.minis[i].cfg.on_top && self.minis[i].w.window().with_winit_window(|w| w.has_wayland()).unwrap_or(false) {
                    self.minis[i].w.set_top(true);
                    alerts::notify("Keep above other windows", "Wayland lets only the desktop decide this. Press Alt+F3 on the mini monitor, then choose More Actions, Keep Above Others.", false);
                }
            }
            "new" => self.open_mini(Default::default()),
            "main" => self.show(),
            "close" => {
                let m = self.minis.remove(i);
                let _ = m.w.hide();
                self.apply_background();
                self.keep_minis();
                // Dropped after its own callback has returned.
                slint::Timer::single_shot(Duration::ZERO, move || drop(m));
                if self.minis.is_empty() && !self.ui.window().is_visible() && self.tray.is_none() {
                    self.quit();
                }
            }
            _ => {}
        }
    }

    /// Remember open mini monitors with their current sizes.
    pub fn keep_minis(&mut self) {
        for m in &mut self.minis {
            let s = m.w.window().size().to_logical(m.w.window().scale_factor());
            if s.width >= 90.0 && s.height >= 30.0 {
                (m.cfg.w, m.cfg.h) = (s.width, s.height);
            }
        }
        self.cfg.minis = self.minis.iter().map(|m| m.cfg.clone()).collect();
        self.save_soon();
    }
}

use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
trait OnWayland {
    fn has_wayland(&self) -> bool;
}
impl OnWayland for winit::window::Window {
    fn has_wayland(&self) -> bool {
        self.window_handle().is_ok_and(|h| matches!(h.as_raw(), RawWindowHandle::Wayland(_)))
    }
}
