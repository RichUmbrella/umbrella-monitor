//! Settings and dashboard layouts, stored in ~/.config/umbrella-monitor/config.json.
use crate::alerts::{self, Rule};
use crate::grid::{self, Rect};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Area,
    Line,
    Bar,
    Meter,
    Gauge,
    Number,
    Multi,
    Cores,
    /// Interactive process table.
    Processes,
    /// Busiest applications; the metric says by what.
    Top,
}

pub const KINDS: [(Kind, &str); 8] = [
    (Kind::Area, "Filled area"),
    (Kind::Line, "Line"),
    (Kind::Bar, "Bars"),
    (Kind::Multi, "Several lines"),
    (Kind::Meter, "Segmented meter"),
    (Kind::Gauge, "Circular gauge"),
    (Kind::Number, "Number only"),
    (Kind::Cores, "Per-core grid"),
];

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct Tile {
    pub id: u32,
    pub kind: Kind,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// First one is drawn, the others are shown as numbers (or as more lines).
    pub metrics: Vec<String>,
    pub title: String,
    /// "#rrggbb", or empty for the category's colour.
    pub color: String,
    pub seconds: u32,
    /// Redraw every n-th reading.
    pub every: u32,
    pub min: Option<f32>,
    pub max: Option<f32>,
    pub line: f32,
    pub fill: f32,
    pub warn: Option<f32>,
}

impl Default for Tile {
    fn default() -> Self {
        Tile { id: 0, kind: Kind::Area, x: 0, y: 0, w: 4, h: 9, metrics: vec![], title: String::new(), color: String::new(), seconds: 60, every: 1, min: None, max: None, line: 1.5, fill: 0.28, warn: None }
    }
}

impl Tile {
    pub fn rect(&self) -> Rect {
        Rect { id: self.id, x: self.x, y: self.y, w: self.w, h: self.h }
    }
    /// Smallest size at which the content is still readable.
    pub fn min_size(&self) -> (i32, i32) {
        match self.kind {
            Kind::Processes => (6, 9),
            Kind::Number => (2, 4),
            Kind::Meter => (3, 5),
            _ => (3, 6),
        }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Layout {
    pub name: String,
    pub locked: bool,
    pub tiles: Vec<Tile>,
}

impl Layout {
    /// Repair anything a hand-edited or foreign file may contain.
    pub fn sane(mut self) -> Self {
        self.name = self.name.trim().chars().take(40).collect();
        self.tiles.truncate(200);
        let mut seen = std::collections::HashSet::new();
        for t in &mut self.tiles {
            while t.id == 0 || !seen.insert(t.id) {
                t.id = t.id.wrapping_add(1).max(1);
            }
            let (w, h) = t.min_size();
            t.w = t.w.clamp(w, grid::COLS);
            t.h = t.h.clamp(h, 80);
            t.y = t.y.clamp(0, 10_000);
            t.seconds = t.seconds.clamp(10, 86_400);
            t.every = t.every.clamp(1, 60);
            t.line = t.line.clamp(0.5, 5.0);
            t.fill = t.fill.clamp(0.0, 1.0);
        }
        let r = grid::compact(&self.tiles.iter().map(Tile::rect).collect::<Vec<_>>(), None);
        self.apply(&r);
        self
    }
    pub fn apply(&mut self, r: &[Rect]) {
        for (t, r) in self.tiles.iter_mut().zip(r) {
            (t.x, t.y, t.w, t.h) = (r.x, r.y, r.w, r.h);
        }
    }
    pub fn next_id(&self) -> u32 {
        self.tiles.iter().map(|t| t.id).max().unwrap_or(0) + 1
    }
}

pub const PRESETS: [&str; 7] = ["Standard", "Gaming", "Development", "Video Editing", "Hardware Diagnostics", "Minimal", "Server Monitoring"];

pub fn preset(name: &str) -> Option<Layout> {
    use Kind::*;
    let mut v: Vec<Tile> = vec![];
    let mut t = |kind, x, y, w, h, m: &[&str]| {
        v.push(Tile { id: v.len() as u32 + 1, kind, x, y, w, h, metrics: m.iter().map(|s| s.to_string()).collect(), ..Default::default() });
    };
    let cpu = ["cpu.usage", "cpu.freq", "cpu.temp"];
    let gpu = ["gpu.usage", "gpu.temp"];
    let mem = ["mem.usage"];
    let disk = ["disk.sys.util"];
    let net = ["net.down", "net.up"];
    match name {
        "Standard" => {
            t(Area, 0, 0, 6, 11, &cpu);
            t(Area, 6, 0, 6, 11, &gpu);
            t(Meter, 0, 11, 4, 9, &mem);
            t(Area, 4, 11, 4, 9, &disk);
            t(Multi, 8, 11, 4, 9, &net);
            t(Processes, 0, 20, 12, 20, &[]);
        }
        "Gaming" => {
            t(Area, 0, 0, 6, 12, &["gpu.usage", "gpu.clock", "gpu.temp"]);
            t(Area, 6, 0, 6, 12, &cpu);
            t(Gauge, 0, 12, 3, 10, &["gpu.temp"]);
            t(Gauge, 3, 12, 3, 10, &["cpu.temp"]);
            t(Meter, 6, 12, 3, 10, &["gpu.vram", "gpu.vramused"]);
            t(Meter, 9, 12, 3, 10, &mem);
            t(Area, 0, 22, 4, 9, &["gpu.power"]);
            t(Line, 4, 22, 4, 9, &["gpu.hotspot", "gpu.memtemp"]);
            t(Multi, 8, 22, 4, 9, &net);
            t(Top, 0, 31, 12, 9, &["top.gpu"]);
        }
        "Development" => {
            t(Area, 0, 0, 5, 11, &cpu);
            t(Cores, 5, 0, 7, 11, &["cpu.threads"]);
            t(Meter, 0, 11, 3, 9, &mem);
            t(Line, 3, 11, 3, 9, &["cpu.load1", "cpu.load5"]);
            t(Multi, 6, 11, 3, 9, &["disk.sys.read", "disk.sys.write"]);
            t(Multi, 9, 11, 3, 9, &net);
            t(Processes, 0, 20, 12, 20, &[]);
        }
        "Video Editing" => {
            t(Area, 0, 0, 4, 11, &cpu);
            t(Area, 4, 0, 4, 11, &gpu);
            t(Area, 8, 0, 4, 11, &["gpu.video", "gpu.power"]);
            t(Meter, 0, 11, 3, 9, &mem);
            t(Meter, 3, 11, 3, 9, &["gpu.vram", "gpu.vramused"]);
            t(Multi, 6, 11, 6, 9, &["disk.sys.read", "disk.sys.write"]);
            t(Processes, 0, 20, 12, 20, &[]);
        }
        "Hardware Diagnostics" => {
            t(Area, 0, 0, 4, 10, &["cpu.temp"]);
            t(Multi, 4, 0, 4, 10, &["gpu.temp", "gpu.hotspot", "gpu.memtemp"]);
            t(Area, 8, 0, 4, 10, &["disk.sys.temp"]);
            t(Line, 0, 10, 4, 10, &["cpu.freqmax", "cpu.freq"]);
            t(Line, 4, 10, 4, 10, &["gpu.clock", "gpu.memclock"]);
            t(Area, 8, 10, 4, 10, &["gpu.power", "cpu.power"]);
            t(Cores, 0, 20, 6, 11, &["cpu.threads"]);
            t(Line, 6, 20, 3, 11, &["gpu.fan"]);
            t(Area, 9, 20, 3, 11, &["mem.pressure"]);
            t(Number, 0, 31, 3, 5, &["disk.sys.smart"]);
            t(Number, 3, 31, 3, 5, &["disk.sys.latency"]);
            t(Number, 6, 31, 3, 5, &["net.retrans"]);
            t(Number, 9, 31, 3, 5, &["sys.uptime"]);
        }
        "Minimal" => {
            t(Area, 0, 0, 6, 14, &cpu);
            t(Area, 6, 0, 6, 14, &gpu);
            t(Meter, 0, 14, 6, 10, &mem);
            t(Multi, 6, 14, 6, 10, &net);
        }
        "Server Monitoring" => {
            t(Area, 0, 0, 4, 10, &cpu);
            t(Line, 4, 0, 4, 10, &["cpu.load1", "cpu.load5", "cpu.load15"]);
            t(Meter, 8, 0, 4, 10, &["mem.usage", "mem.swap"]);
            t(Multi, 0, 10, 6, 10, &net);
            t(Multi, 6, 10, 6, 10, &["disk.sys.read", "disk.sys.write"]);
            t(Meter, 0, 20, 3, 6, &["fs./.used", "fs./.free"]);
            t(Number, 3, 20, 3, 6, &["sys.uptime"]);
            t(Number, 6, 20, 3, 6, &["sys.procs"]);
            t(Number, 9, 20, 3, 6, &["net.retrans"]);
            t(Processes, 0, 26, 12, 16, &[]);
        }
        _ => return None,
    }
    Some(Layout { name: name.into(), locked: false, tiles: v }.sane())
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct Col {
    pub id: String,
    pub w: f32,
    pub on: bool,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct Mini {
    pub metrics: Vec<String>,
    pub vertical: bool,
    pub font: f32,
    pub graphs: bool,
    pub borderless: bool,
    pub on_top: bool,
    pub w: f32,
    pub h: f32,
}

impl Default for Mini {
    fn default() -> Self {
        Mini { metrics: ["cpu.usage", "gpu.usage", "mem.usage", "cpu.temp"].map(String::from).to_vec(), vertical: true, font: 13.0, graphs: true, borderless: true, on_top: true, w: 240.0, h: 200.0 }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct Config {
    pub theme: String,
    pub accent: String,
    pub colors: BTreeMap<String, String>,
    pub scale: f32,
    pub font: f32,
    pub compact: bool,
    pub radius: f32,
    pub animations: bool,

    pub interval: u32,
    pub slow: u32,
    pub keep_minutes: u32,
    pub hidden_sensors: Vec<String>,
    pub fahrenheit: bool,
    pub net_bytes: bool,
    /// While hidden: "full", "reduced" or "paused".
    pub background: String,
    pub ping: String,

    pub start_minimized: bool,
    pub minimize_to_tray: bool,
    pub close_to_tray: bool,
    pub restore_window: bool,
    pub remember_layout: bool,
    pub confirm_end: bool,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
    pub sidebar_small: bool,

    pub show_kernel: bool,
    /// "groups", "tree" or "flat"
    pub view: String,
    pub columns: BTreeMap<String, Vec<Col>>,
    pub sort: BTreeMap<String, (String, bool)>,
    pub pinned: Vec<String>,
    pub watched: Vec<String>,

    pub record: bool,
    pub record_days: u32,
    pub rules: Vec<Rule>,
    pub events: Vec<alerts::Event>,

    pub layout: String,
    pub layouts: Vec<Layout>,
    pub minis: Vec<Mini>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            theme: "dark".into(),
            accent: "#58C7FF".into(),
            colors: Default::default(),
            scale: 1.0,
            font: 13.0,
            compact: false,
            radius: 8.0,
            animations: true,
            interval: 1000,
            slow: 5,
            keep_minutes: 60,
            hidden_sensors: vec![],
            fahrenheit: false,
            net_bytes: false,
            background: "reduced".into(),
            ping: String::new(),
            start_minimized: false,
            minimize_to_tray: false,
            close_to_tray: true,
            restore_window: true,
            remember_layout: true,
            confirm_end: true,
            width: 1440.0,
            height: 900.0,
            maximized: false,
            sidebar_small: false,
            show_kernel: false,
            view: "groups".into(),
            columns: Default::default(),
            sort: Default::default(),
            pinned: vec![],
            watched: vec![],
            record: false,
            record_days: 7,
            rules: alerts::defaults(),
            events: vec![],
            layout: "Standard".into(),
            layouts: vec![],
            minis: vec![],
        }
    }
}

pub const COLORS: [(&str, &str); 7] = [("cpu", "#4CB4F0"), ("gpu", "#A55CF0"), ("memory", "#4FE3D0"), ("storage", "#F2CB57"), ("network", "#F26BAE"), ("temperature", "#FF9A4D"), ("power", "#A6DB4C")];

pub fn valid_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

impl Config {
    pub fn sane(mut self) -> Self {
        let d = Config::default();
        let ok = |v: f32, a: f32, b: f32, d: f32| if v.is_finite() { v.clamp(a, b) } else { d };
        if !["dark", "light", "system"].contains(&self.theme.as_str()) {
            self.theme = d.theme;
        }
        if !["full", "reduced", "paused"].contains(&self.background.as_str()) {
            self.background = d.background;
        }
        if !["groups", "tree", "flat"].contains(&self.view.as_str()) {
            self.view = d.view;
        }
        if !valid_color(&self.accent) {
            self.accent = d.accent;
        }
        self.colors.retain(|_, c| valid_color(c));
        self.scale = ok(self.scale, 0.75, 2.0, 1.0);
        self.font = ok(self.font, 11.0, 18.0, 13.0);
        self.radius = ok(self.radius, 0.0, 16.0, 8.0);
        self.interval = self.interval.clamp(250, 10_000);
        self.slow = self.slow.clamp(2, 60);
        self.keep_minutes = self.keep_minutes.clamp(5, 60);
        self.record_days = self.record_days.clamp(1, 365);
        self.width = ok(self.width, 640.0, 16000.0, 1440.0);
        self.height = ok(self.height, 420.0, 16000.0, 900.0);
        for m in &mut self.minis {
            m.font = ok(m.font, 9.0, 32.0, 13.0);
            m.w = ok(m.w, 100.0, 4000.0, 240.0);
            m.h = ok(m.h, 30.0, 4000.0, 200.0);
        }
        self.minis.truncate(16);
        let n = self.events.len().saturating_sub(200);
        self.events.drain(..n);
        self.layouts = self.layouts.into_iter().map(Layout::sane).filter(|l| !l.name.is_empty()).collect();
        self
    }

    pub fn color(&self, key: &str) -> String {
        self.colors.get(key).cloned().or_else(|| COLORS.iter().find(|c| c.0 == key).map(|c| c.1.to_string())).unwrap_or_else(|| self.accent.clone())
    }

    pub fn layout_names(&self) -> Vec<String> {
        let mut v: Vec<String> = PRESETS.iter().map(|s| s.to_string()).collect();
        v.extend(self.layouts.iter().filter(|l| !PRESETS.contains(&l.name.as_str())).map(|l| l.name.clone()));
        v
    }

    /// The user's version of a layout, else the built-in one.
    pub fn get_layout(&self, name: &str) -> Layout {
        self.layouts.iter().find(|l| l.name == name).cloned().or_else(|| preset(name)).unwrap_or_else(|| preset("Standard").unwrap())
    }

    pub fn put_layout(&mut self, l: Layout) {
        match self.layouts.iter_mut().find(|x| x.name == l.name) {
            Some(x) => *x = l,
            None => self.layouts.push(l),
        }
    }

    pub fn free_name(&self, want: &str) -> String {
        let names = self.layout_names();
        let base = if want.trim().is_empty() { "My layout" } else { want.trim() };
        let mut n = base.to_string();
        let mut i = 2;
        while names.contains(&n) {
            n = format!("{base} {i}");
            i += 1;
        }
        n
    }
}

pub fn path() -> PathBuf {
    crate::os::config_home().join("umbrella-monitor/config.json")
}

/// Returns the settings and, if the file was damaged, a message about where it was kept.
pub fn load(p: &Path) -> (Config, Option<String>) {
    let t = match std::fs::read_to_string(p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Config::default(), None),
        Err(e) => return (Config::default(), Some(format!("Your settings could not be read ({e}). Defaults are in use."))),
    };
    match serde_json::from_str::<Config>(&t) {
        Ok(c) => (c.sane(), None),
        Err(_) => {
            let bak = p.with_extension("json.bak");
            let kept = std::fs::rename(p, &bak).is_ok();
            let more = if kept { format!(" The damaged file was kept as {}.", bak.display()) } else { String::new() };
            (Config::default(), Some(format!("Your settings file was damaged, so defaults are in use.{more}")))
        }
    }
}

pub fn save(p: &Path, c: &Config) -> std::io::Result<()> {
    crate::os::write_atomic(p, &serde_json::to_vec_pretty(c)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presets_are_settled() {
        for p in PRESETS {
            let l = preset(p).unwrap();
            let r: Vec<_> = l.tiles.iter().map(Tile::rect).collect();
            assert_eq!(grid::compact(&r, None), r, "{p}");
        }
    }
    #[test]
    fn save_load_and_damage() {
        let d = std::env::temp_dir().join(format!("um-cfg-{}", std::process::id()));
        let p = d.join("config.json");
        assert!(load(&p).1.is_none(), "a first start is not an error");
        let mut c = Config { interval: 2000, ..Default::default() };
        c.put_layout(Layout { name: "Mine".into(), ..preset("Gaming").unwrap() });
        save(&p, &c).unwrap();
        assert_eq!(load(&p).0, c);
        std::fs::write(&p, "{ \"theme\": \"neon\", \"interval\": 1, \"new\": 3 }").unwrap();
        let (c, m) = load(&p);
        assert!(m.is_none() && c.theme == "dark" && c.interval == 250, "odd values are repaired");
        std::fs::write(&p, "{ broken").unwrap();
        assert!(load(&p).1.unwrap().contains("config.json.bak"));
        assert_eq!(std::fs::read_to_string(d.join("config.json.bak")).unwrap(), "{ broken");
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn foreign_layouts_are_repaired() {
        let l: Layout = serde_json::from_str(r#"{"name":"x","tiles":[{"id":1,"w":99,"h":-4},{"id":1,"x":-5,"kind":"gauge"}]}"#).unwrap();
        let l = l.sane();
        assert_ne!(l.tiles[0].id, l.tiles[1].id);
        assert!(!l.tiles[0].rect().hits(&l.tiles[1].rect()) && l.tiles[0].w == 12);
    }
}
