//! The dashboard: turning saved tiles into what is drawn, and customizing them.
use super::*;
use crate::config::{Kind, Layout, Tile, KINDS, PRESETS};
use crate::grid::{self, Rect};
use crate::sys::{Cat, Info, Unit};
use crate::{Grid, LibItem, Series, TileData, TopItem};

#[derive(Default)]
pub struct Dash {
    pub edit: Option<Edit>,
    /// The layout on screen, including changes not yet confirmed with Done.
    cur: Layout,
    model: Rc<VecModel<TileData>>,
    width: f32,
    pub has_table: bool,
    lib: Lib,
    picks: Vec<String>,
}

pub struct Edit {
    start: Layout,
    undo: Vec<Layout>,
    redo: Vec<Layout>,
    drag: Option<Drag>,
}

struct Drag {
    id: u32,
    resize: bool,
    /// Where in the tile it was grabbed.
    off: (f32, f32),
    before: Layout,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Lib {
    #[default]
    Add,
    Pick(u32),
    Rule,
}

const NARROW: f32 = 760.0;
const SPANS: [u32; 6] = [30, 60, 300, 900, 3600, 86400];
const EVERY: [u32; 4] = [1, 2, 5, 10];
/// Tiles that are not a single metric.
const SPECIAL: [(&str, &str, &str); 5] = [
    ("Processes", "Interactive table to search, sort and end tasks", "processes"),
    ("Top apps by CPU", "The applications using the processor most", "top.cpu"),
    ("Top apps by memory", "The applications using most memory", "top.mem"),
    ("Top apps by GPU", "The applications using the graphics card most", "top.gpu"),
    ("CPU threads", "One small graph for each processor thread", "cores"),
];

fn title(t: &Tile, infos: impl Fn(&str) -> Option<Info>) -> String {
    if !t.title.is_empty() {
        return t.title.clone();
    }
    let m = t.metrics.first().map_or("", |m| m.as_str());
    match (t.kind, m) {
        (Kind::Processes, _) => "Processes".into(),
        (Kind::Cores, _) => "CPU threads".into(),
        (Kind::Top, "top.mem") => "Top apps by memory".into(),
        (Kind::Top, "top.gpu") => "Top apps by GPU".into(),
        (Kind::Top, _) => "Top apps by CPU".into(),
        (_, "cpu.usage") => "CPU".into(),
        (_, "gpu.usage") => "GPU".into(),
        (_, "mem.usage") => "Memory".into(),
        (_, "net.down" | "net.up") => "Network".into(),
        (_, m) if m.starts_with("disk.") && m.ends_with(".util") => "Disk".into(),
        (Kind::Multi, m) if m.starts_with("disk.") && (m.ends_with(".read") || m.ends_with(".write")) => "Disk activity".into(),
        (Kind::Multi, m) if m.ends_with(".temp") && t.metrics.len() > 1 => "Temperatures".into(),
        (_, m) => infos(m).map_or_else(|| m.to_string(), |i| i.name),
    }
}

/// Shades for the second and later lines in one graph.
fn shade(c: slint::Color, i: usize, dark: bool) -> slint::Color {
    let other = if dark { slint::Color::from_rgb_u8(255, 255, 255) } else { slint::Color::from_rgb_u8(20, 22, 28) };
    match i {
        0 => c,
        1 => c.mix(&other, 0.55),
        2 => c.mix(&slint::Color::from_rgb_u8(88, 199, 255), 0.35),
        3 => c.mix(&slint::Color::from_rgb_u8(242, 203, 87), 0.35),
        _ => c.mix(&slint::Color::from_rgb_u8(166, 219, 76), 0.35),
    }
}

impl State {
    pub fn color_key(&self, metric: &str) -> &'static str {
        view::read(|v| {
            let Some(i) = v.store.info(metric) else {
                return match metric {
                    m if m.starts_with("gpu") || m == "top.gpu" => "gpu",
                    m if m.starts_with("mem") || m == "top.mem" => "memory",
                    m if m.starts_with("disk") || m.starts_with("fs") => "storage",
                    m if m.starts_with("net") => "network",
                    _ => "cpu",
                };
            };
            match (i.unit, i.cat) {
                (Unit::Celsius, _) => "temperature",
                (Unit::Watts, _) => "power",
                (_, Cat::Gpu) => "gpu",
                (_, Cat::Memory) => "memory",
                (_, Cat::Storage) => "storage",
                (_, Cat::Network) => "network",
                (_, Cat::Sensors) => "temperature",
                _ => "cpu",
            }
        })
    }

    fn info(&self, id: &str) -> Option<Info> {
        view::read(|v| v.store.info(id).cloned())
    }

    fn tile_data(&self, t: &Tile, r: &Rect) -> TileData {
        let first = t.metrics.first().cloned().unwrap_or_default();
        let main = if t.color.is_empty() { self.cfg.color(self.color_key(if t.kind == Kind::Cores { "cpu.usage" } else { &first })) } else { t.color.clone() };
        let main = color(&main);
        let unit = self.info(&first).map(|i| i.unit);
        let mut metrics = t.metrics.clone();
        // Lines share one scale, so other units are shown as numbers only.
        metrics.sort_by_key(|m| self.info(m).map(|i| i.unit) != unit);
        let same: Vec<String> = metrics.iter().filter(|m| self.info(m).map(|i| i.unit) == unit).cloned().collect();
        let share = if t.kind == Kind::Multi { same.join(",") } else { String::new() };
        let n = |v: Option<f32>| v.map(|v| v.to_string()).unwrap_or_default();
        let src = |m: &str| format!("{m}|{}|{}|{}|{share}", t.seconds, n(t.min), n(t.max));
        let shown = if t.kind == Kind::Multi { &same[..] } else { &metrics[..] };
        let lines = if matches!(t.kind, Kind::Multi | Kind::Meter) { shown.len() } else { 1 };
        let ready = view::read(|v| !v.store.infos().is_empty());
        let missing = match (t.kind, self.info(&first)) {
            (Kind::Processes | Kind::Top | Kind::Cores, _) => String::new(),
            (_, Some(i)) => i.missing.unwrap_or_default().trim_end_matches('.').into(),
            (_, None) if !ready => String::new(),
            (_, None) if first.starts_with("proc.") => String::new(),
            _ => "This computer does not have this sensor".into(),
        };
        TileData {
            id: t.id as i32,
            kind: t.kind as i32,
            title: title(t, |m| self.info(m)).into(),
            color: main,
            x: r.x,
            y: r.y,
            w: r.w,
            h: r.h,
            src: src(&first).into(),
            series: model(shown.iter().take(lines).enumerate().map(|(i, m)| Series { src: src(m).into(), color: shade(main, i, self.dark()), name: "".into() }).collect()),
            metrics: strings(&metrics),
            line: t.line,
            fill: t.fill,
            every: t.every as i32,
            seconds: t.seconds as i32,
            missing: missing.into(),
        }
    }

    fn rects(&self) -> Vec<Rect> {
        self.dash.cur.tiles.iter().map(Tile::rect).collect()
    }

    /// Rebuild every tile. Tiles whose content did not change are left alone.
    pub fn show_tiles(&mut self) {
        let narrow = self.dash.edit.is_none() && self.dash.width > 0.0 && self.dash.width < NARROW;
        let r = if narrow { grid::narrow(&self.rects()) } else { self.rects() };
        let new: Vec<TileData> = self.dash.cur.tiles.iter().zip(&r).map(|(t, r)| self.tile_data(t, r)).collect();
        let m = self.dash.model.clone();
        while m.row_count() > new.len() {
            m.remove(m.row_count() - 1);
        }
        for (i, d) in new.into_iter().enumerate() {
            if i < m.row_count() { m.set_row_data(i, d) } else { m.push(d) }
        }
        self.dash.has_table = self.dash.cur.tiles.iter().any(|t| t.kind == Kind::Processes);
        view::write(|v| {
            v.subs = self.dash.cur.tiles.iter().filter(|t| t.title.is_empty() || !t.metrics.is_empty()).map(|t| (t.id as i32, if t.kind == Kind::Cores { "cpu.usage".into() } else { t.metrics.first().cloned().unwrap_or_default() })).collect();
            v.warns = self.dash.cur.tiles.iter().filter_map(|t| Some((t.id as i32, (t.metrics.first()?.clone(), t.warn?)))).collect();
        });
        let g = self.ui.global::<Grid>();
        let bottom = r.iter().map(|r| r.y + r.h).max().unwrap_or(1);
        g.set_bottom(bottom);
        if self.dash.edit.is_none() {
            g.set_rows(bottom);
        }
        g.set_locked(self.dash.cur.locked);
        g.set_custom(!PRESETS.contains(&self.dash.cur.name.as_str()));
        if let Some(e) = &self.dash.edit {
            g.set_can_undo(!e.undo.is_empty());
            g.set_can_redo(!e.redo.is_empty());
        }
        self.load_day();
    }

    pub fn show_layouts(&mut self) {
        let names = self.cfg.layout_names();
        let g = self.ui.global::<Grid>();
        g.set_layout(names.iter().position(|n| *n == self.cfg.layout).unwrap_or(0) as i32);
        g.set_layouts(strings(&names));
    }

    pub fn start_dash(&mut self) {
        self.ui.global::<Grid>().set_tiles(ModelRc::from(self.dash.model.clone()));
        let n = self.cfg.layout.clone();
        self.use_layout(&n);
    }

    pub fn use_layout(&mut self, name: &str) {
        if self.dash.edit.is_some() {
            return self.toast("Finish customizing first, with Done or Cancel.");
        }
        self.dash.cur = self.cfg.get_layout(name);
        self.cfg.layout = self.dash.cur.name.clone();
        // Old tiles must not morph into new ones.
        self.dash.model.set_vec(vec![]);
        self.show_layouts();
        self.show_tiles();
        self.save_soon();
        if self.page() == 0 {
            self.refresh_page();
        }
        self.update_tray();
    }

    pub fn refresh_dash(&mut self) {
        if self.dash.has_table {
            self.refresh_procs();
        }
        let mut done = vec![];
        for t in self.dash.cur.tiles.iter().filter(|t| t.kind == Kind::Top).map(|t| t.metrics.first().cloned().unwrap_or_default()).collect::<Vec<_>>() {
            if !done.contains(&t) {
                let m = model(self.top(&t));
                let g = self.ui.global::<Grid>();
                match t.as_str() {
                    "top.gpu" => g.set_top_gpu(m),
                    "top.mem" => g.set_top_mem(m),
                    _ => g.set_top_cpu(m),
                }
                done.push(t);
            }
        }
    }

    pub fn ranked(&self, by: &str) -> Vec<(usize, f64)> {
        let val = |p: &Proc| match by {
            "top.gpu" => p.gpu.unwrap_or(0.0) as f64,
            "top.mem" => p.mem,
            _ => p.cpu as f64,
        };
        let mut v: Vec<(usize, f64)> = self.groups.iter().enumerate().filter(|(_, g)| g.key != "kernel").map(|(i, g)| (i, g.members.iter().map(|&m| val(&self.procs[m])).sum())).filter(|x| x.1 > 0.04).collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v
    }

    fn top(&mut self, by: &str) -> Vec<TopItem> {
        let v = self.ranked(by);
        let max = v.first().map_or(1.0, |x| x.1);
        v.into_iter()
            .take(12)
            .map(|(i, x)| {
                let (name, icon) = (self.groups[i].name.clone(), self.groups[i].icon.clone());
                TopItem { name: name.into(), icon: self.image(&icon), part: (x / max) as f32, value: if by == "top.mem" { fmt::bytes(x) } else { format!("{:.1}%", x.min(100.0)) }.into() }
            })
            .collect()
    }

    /// Change the layout on screen; undoable while customizing, saved at once otherwise.
    fn change(&mut self, f: impl FnOnce(&mut Layout)) {
        let before = self.dash.cur.clone();
        f(&mut self.dash.cur);
        if self.dash.cur == before {
            return;
        }
        match &mut self.dash.edit {
            Some(e) => {
                e.undo.push(before);
                e.redo.clear();
            }
            None => {
                self.cfg.put_layout(self.dash.cur.clone());
                self.save_soon();
            }
        }
        self.show_tiles();
        self.refresh_page();
    }

    pub fn add_tile(&mut self, mut t: Tile) {
        self.change(|l| {
            t.id = l.next_id();
            let (w, h) = t.min_size();
            t.w = t.w.max(w);
            t.h = t.h.max(h);
            let r: Vec<Rect> = l.tiles.iter().map(Tile::rect).collect();
            (t.x, t.y) = grid::spot(&r, t.w, t.h);
            l.tiles.push(t);
        });
        if let Some(t) = self.dash.cur.tiles.last() {
            let g = self.ui.global::<Grid>();
            g.set_selected(t.id as i32);
            g.set_reveal(t.y);
        }
    }

    fn tile(&self, id: i32) -> Option<&Tile> {
        self.dash.cur.tiles.iter().find(|t| t.id as i32 == id)
    }

    fn edit(&mut self) {
        if self.dash.edit.is_none() {
            self.dash.edit = Some(Edit { start: self.dash.cur.clone(), undo: vec![], redo: vec![], drag: None });
            let g = self.ui.global::<Grid>();
            g.set_selected(self.dash.cur.tiles.first().map_or(-1, |t| t.id as i32));
            g.set_editing(true);
            self.show_tiles();
        }
    }

    fn end_edit(&mut self, keep: bool) {
        let Some(e) = self.dash.edit.take() else { return };
        if keep {
            if self.dash.cur != e.start {
                self.cfg.put_layout(self.dash.cur.clone());
                self.save_soon();
            }
        } else {
            self.dash.cur = e.start;
        }
        let g = self.ui.global::<Grid>();
        g.set_editing(false);
        g.set_dragging(false);
        g.set_selected(-1);
        self.show_tiles();
        self.refresh_page();
    }

    fn step(&mut self, back: bool) {
        let Some(e) = &mut self.dash.edit else { return };
        let (from, to) = if back { (&mut e.undo, &mut e.redo) } else { (&mut e.redo, &mut e.undo) };
        if let Some(l) = from.pop() {
            to.push(std::mem::replace(&mut self.dash.cur, l));
            self.show_tiles();
            self.refresh_page();
        }
    }

    /// Tile under the pointer and what part of it: 0 body, 1 menu dots, 2 resize corner.
    fn hit(&self, x: f32, y: f32, px: f32, py: f32) -> Option<(u32, u8)> {
        let gap = self.gap();
        self.dash.cur.tiles.iter().find_map(|t| {
            let (l, top) = (t.x as f32 * px, t.y as f32 * py);
            let (r, b) = (l + t.w as f32 * px - gap, top + t.h as f32 * py - gap);
            if x < l || y < top || x > r || y > b {
                return None;
            }
            let part = if x > r - 26.0 && y > b - 26.0 { 2 } else if x > r - 42.0 && y < top + 40.0 { 1 } else { 0 };
            Some((t.id, part))
        })
    }

    fn gap(&self) -> f32 {
        if self.cfg.compact { 8.0 } else { 12.0 }
    }

    fn down(&mut self, x: f32, y: f32, px: f32, py: f32) {
        let Some((id, part)) = self.hit(x, y, px, py) else { return };
        let g = self.ui.global::<Grid>();
        g.set_selected(id as i32);
        if self.dash.cur.locked {
            return self.toast("Tile positions are locked. Unlock them in the layout options.");
        }
        let t = self.tile(id as i32).unwrap();
        let off = if part == 2 { (x - (t.x + t.w) as f32 * px, y - (t.y + t.h) as f32 * py) } else { (x - t.x as f32 * px, y - t.y as f32 * py) };
        g.set_ghost_dx(off.0);
        g.set_ghost_dy(off.1);
        let before = self.dash.cur.clone();
        if let Some(e) = &mut self.dash.edit {
            e.drag = Some(Drag { id, resize: part == 2, off, before });
        }
        self.ui.global::<Grid>().set_cursor(if part == 2 { 3 } else { 2 });
    }

    fn drag(&mut self, x: f32, y: f32, px: f32, py: f32) {
        let Some(e) = &self.dash.edit else { return };
        let g = self.ui.global::<Grid>();
        let Some(d) = &e.drag else {
            let c = match self.hit(x, y, px, py) {
                None | Some((_, 1)) => 0,
                Some((_, 2)) => 3,
                _ => 1,
            };
            if g.get_cursor() != c {
                g.set_cursor(c);
            }
            return;
        };
        let t = d.before.tiles.iter().find(|t| t.id == d.id).unwrap();
        let mut to = t.rect();
        if d.resize {
            let (mw, mh) = t.min_size();
            to.w = (((x - d.off.0) / px).round() as i32 - t.x).clamp(mw, grid::COLS - t.x);
            to.h = (((y - d.off.1) / py).round() as i32 - t.y).clamp(mh, 80);
        } else {
            to.x = ((x - d.off.0) / px).round() as i32;
            to.y = ((y - d.off.1) / py).round() as i32;
        }
        let from: Vec<Rect> = d.before.tiles.iter().map(Tile::rect).collect();
        let new = grid::place(&from, to);
        let (id, resize) = (d.id, d.resize);
        let same = new == self.rects();
        if same && (resize || g.get_dragging()) {
            return;
        }
        self.dash.cur.apply(&new);
        let i = self.dash.cur.tiles.iter().position(|t| t.id == id).unwrap();
        g.set_ghost(self.tile_data(&self.dash.cur.tiles[i], &new[i]));
        if !resize {
            g.set_dragging(true);
        }
        self.place_tiles(&new);
    }

    /// Only positions changed.
    fn place_tiles(&self, r: &[Rect]) {
        let m = &self.dash.model;
        for (i, r) in r.iter().enumerate() {
            let Some(mut d) = m.row_data(i) else { continue };
            if (d.x, d.y, d.w, d.h) != (r.x, r.y, r.w, r.h) {
                (d.x, d.y, d.w, d.h) = (r.x, r.y, r.w, r.h);
                m.set_row_data(i, d);
            }
        }
        self.ui.global::<Grid>().set_bottom(r.iter().map(|r| r.y + r.h).max().unwrap_or(1));
    }

    fn drop_tile(&mut self) {
        let Some(e) = &mut self.dash.edit else { return };
        let Some(d) = e.drag.take() else { return };
        if d.before != self.dash.cur {
            e.undo.push(d.before);
            e.redo.clear();
        }
        let g = self.ui.global::<Grid>();
        g.set_dragging(false);
        g.set_cursor(1);
        self.show_tiles();
    }

    fn grid_key(&mut self, k: &str) {
        let sel = self.ui.global::<Grid>().get_selected();
        if k == "next" {
            let t = &self.dash.cur.tiles;
            if !t.is_empty() {
                let i = t.iter().position(|t| t.id as i32 == sel).map_or(0, |i| (i + 1) % t.len());
                self.ui.global::<Grid>().set_selected(t[i].id as i32);
            }
            return;
        }
        let Some(t) = self.tile(sel).cloned() else { return };
        if k == "delete" {
            return self.tile_menu(sel, "remove");
        }
        if self.dash.cur.locked {
            return self.toast("Tile positions are locked. Unlock them in the layout options.");
        }
        let (mw, mh) = t.min_size();
        let mut r = t.rect();
        match k {
            "left" => r.x -= 1,
            "right" => r.x += 1,
            // Tiles float up, so a small step down would snap straight back.
            "up" => r.y = self.neighbour(&r, true).unwrap_or(r.y - 1),
            "down" => r.y = self.neighbour(&r, false).unwrap_or(r.y + 1),
            "narrower" => r.w = (r.w - 1).max(mw),
            "wider" => r.w = (r.w + 1).min(grid::COLS - r.x),
            "shorter" => r.h = (r.h - 1).max(mh),
            "taller" => r.h = (r.h + 1).min(80),
            _ => return,
        }
        let new = grid::place(&self.rects(), r);
        self.change(|l| l.apply(&new));
    }

    fn neighbour(&self, r: &Rect, up: bool) -> Option<i32> {
        let over = self.dash.cur.tiles.iter().map(Tile::rect).filter(|o| o.id != r.id && o.x < r.x + r.w && r.x < o.x + o.w);
        if up { over.filter(|o| o.y < r.y).map(|o| o.y).max() } else { over.filter(|o| o.y > r.y).map(|o| o.y + o.h - r.h.min(o.h) + 1).min() }
    }

    fn open_tile(&mut self, id: i32) {
        let Some(t) = self.tile(id) else { return };
        let m = t.metrics.first().cloned().unwrap_or_default();
        if matches!(t.kind, Kind::Processes | Kind::Top) || m.starts_with("proc.") || m == "sys.procs" {
            return self.go(1);
        }
        let m = if t.kind == Kind::Cores { "cpu.usage".into() } else { view::read(|v| v.store.resolve(&m)) };
        self.open_card(&m);
    }

    fn tile_menu(&mut self, id: i32, what: &str) {
        let t = self.tile(id).cloned();
        match (what, t) {
            ("settings", Some(t)) => self.tile_dialog(t),
            ("metrics", Some(t)) if matches!(t.kind, Kind::Processes | Kind::Top | Kind::Cores) => self.toast("This tile always shows the same information."),
            ("metrics", Some(t)) => {
                self.dash.lib = Lib::Pick(t.id);
                self.dash.picks = t.metrics.clone();
                self.dialog("metrics", "Choose metrics", "The first metric you choose is drawn. Others appear as numbers, or as more lines in \"Several lines\" graphs.", "Apply", false, move |s| {
                    let p = s.dash.picks.clone();
                    if p.is_empty() {
                        return Err("Choose at least one metric.".into());
                    }
                    s.change(|l| if let Some(x) = l.tiles.iter_mut().find(|x| x.id == t.id) { x.metrics = p });
                    Ok(())
                });
                self.fill_library("");
            }
            ("rename", Some(t)) => {
                let now = title(&t, |m| self.info(m));
                self.ask_name("Rename tile", &now, "Rename", move |s, n| {
                    s.change(|l| if let Some(x) = l.tiles.iter_mut().find(|x| x.id == t.id) { x.title = n.chars().take(60).collect() });
                    Ok(())
                });
            }
            ("duplicate", Some(t)) => self.add_tile(t),
            ("remove", Some(t)) => {
                let before = self.dash.cur.clone();
                self.change(|l| {
                    l.tiles.retain(|x| x.id != t.id);
                    let r = grid::compact(&l.tiles.iter().map(Tile::rect).collect::<Vec<_>>(), None);
                    l.apply(&r);
                });
                // While customizing there is a normal undo button.
                if self.dash.edit.is_none() {
                    let n = title(&t, |m| self.info(m));
                    self.toast_with(&format!("{n} was removed."), "Undo", move |s| if s.dash.cur.name == before.name { s.change(|l| *l = before.clone()) });
                }
            }
            ("save-as", _) => {
                let n = self.cfg.free_name("My layout");
                self.ask_name("Save as new layout", &n, "Save", |s, n| {
                    let n: String = n.chars().take(40).collect();
                    if s.cfg.layout_names().contains(&n) {
                        return Err("A layout with this name exists already.".into());
                    }
                    let l = Layout { name: n.clone(), ..s.dash.cur.clone() };
                    // The layout this one started from stays as it was.
                    if s.dash.edit.is_some() {
                        s.end_edit(false);
                    }
                    s.cfg.put_layout(l);
                    s.use_layout(&n);
                    Ok(())
                });
            }
            ("rename-layout", _) => {
                let old = self.dash.cur.name.clone();
                self.ask_name("Rename layout", &old.clone(), "Rename", move |s, n| {
                    let n: String = n.chars().take(40).collect();
                    if n != old && s.cfg.layout_names().contains(&n) {
                        return Err("A layout with this name exists already.".into());
                    }
                    if let Some(l) = s.cfg.layouts.iter_mut().find(|l| l.name == old) {
                        l.name = n.clone();
                    }
                    s.use_layout(&n);
                    Ok(())
                });
            }
            ("lock", _) => self.change(|l| l.locked = !l.locked),
            ("reset", _) => {
                let n = self.dash.cur.name.clone();
                self.reset_layout(&n);
            }
            ("delete-layout", _) => {
                let n = self.dash.cur.name.clone();
                self.delete_layout(&n);
            }
            ("export", _) => {
                let l = self.dash.cur.clone();
                self.export_layout(&l);
            }
            ("import", _) => self.open_file("Import layout", "json", |s, t| {
                let l: Layout = serde_json::from_str(&t).map_err(|_| "This file is not an Umbrella Monitor layout.".to_string())?;
                let l = l.sane();
                if l.tiles.is_empty() {
                    return Err("This file is not an Umbrella Monitor layout.".into());
                }
                let n = s.cfg.free_name(&l.name);
                s.cfg.put_layout(Layout { name: n.clone(), ..l });
                s.use_layout(&n);
                s.toast(&format!("Imported as \"{n}\"."));
                Ok(())
            }),
            _ => {}
        }
    }

    pub fn export_layout(&mut self, l: &Layout) {
        let name = format!("{}.json", l.name.to_lowercase().replace([' ', '/'], "-"));
        match serde_json::to_vec_pretty(l) {
            Ok(d) => self.save_file("Export layout", &name, "json", d),
            Err(e) => self.toast(&e.to_string()),
        }
    }

    pub fn reset_layout(&mut self, name: &str) {
        let n = name.to_string();
        self.dialog("confirm", &format!("Reset {name}?"), "Your changes to this layout are replaced by the original.", "Reset", true, move |s| {
            s.end_edit(false);
            s.cfg.layouts.retain(|l| l.name != n);
            let now = s.cfg.layout.clone();
            s.use_layout(&now);
            Ok(())
        });
    }

    pub fn delete_layout(&mut self, name: &str) {
        let n = name.to_string();
        self.dialog("confirm", &format!("Delete {name}?"), "The layout is removed for good. Export it first if you may want it back.", "Delete", true, move |s| {
            s.end_edit(false);
            s.cfg.layouts.retain(|l| l.name != n);
            let now = s.cfg.layout.clone();
            s.use_layout(&now);
            Ok(())
        });
    }

    fn tile_dialog(&mut self, t: Tile) {
        let d = self.ui.global::<Dialog>();
        let graph = !matches!(t.kind, Kind::Processes | Kind::Top);
        let unit = t.metrics.first().and_then(|m| self.info(m)).map_or(Unit::Percent, |i| i.unit);
        let e = |v: Option<f32>| v.map(|v| fmt::to_entry(v, unit)).unwrap_or_default();
        d.set_t_graph(graph);
        d.set_t_kinds(strings(KINDS.iter().map(|k| k.1)));
        d.set_t_kind(KINDS.iter().position(|k| k.0 == t.kind).unwrap_or(0) as i32);
        d.set_input(t.title.as_str().into());
        d.set_t_auto(t.color.is_empty());
        d.set_t_color(if t.color.is_empty() { slint::Color::default() } else { color(&t.color) });
        d.set_t_span(index(&SPANS, t.seconds));
        d.set_t_every(index(&EVERY, t.every));
        d.set_t_min(e(t.min).into());
        d.set_t_max(e(t.max).into());
        d.set_t_warn(e(t.warn).into());
        d.set_t_unit(fmt::entry_unit(unit).into());
        d.set_t_line(t.line);
        d.set_t_fill(t.fill * 100.0);
        self.dialog("tile", "Tile settings", "", "Apply", false, move |s| {
            let d = s.ui.global::<Dialog>();
            let mut n = t.clone();
            n.title = d.get_input().trim().chars().take(60).collect();
            n.color = if d.get_t_auto() { String::new() } else { hex(d.get_t_color()) };
            if graph {
                let num = |v: SharedString, what: &str| {
                    if v.trim().is_empty() { Ok(None) } else { fmt::from_entry(&v, unit).map(Some).ok_or(format!("{what} is not a number.")) }
                };
                n.min = num(d.get_t_min(), "The lowest value")?;
                n.max = num(d.get_t_max(), "The highest value")?;
                n.warn = num(d.get_t_warn(), "The limit for turning red")?;
                if n.min.zip(n.max).is_some_and(|(a, b)| a >= b) {
                    return Err("The highest value must be above the lowest.".into());
                }
                n.kind = KINDS[d.get_t_kind().clamp(0, 7) as usize].0;
                n.seconds = at(&SPANS, d.get_t_span());
                n.every = at(&EVERY, d.get_t_every());
                n.line = d.get_t_line();
                n.fill = d.get_t_fill() / 100.0;
                if n.seconds == 86400 && !s.cfg.record {
                    return Err("The last 24 hours can only be shown while history is recorded. Turn on recording on the History page first.".into());
                }
                let (w, h) = n.min_size();
                n.w = n.w.max(w);
                n.h = n.h.max(h);
            }
            s.change(|l| {
                if let Some(x) = l.tiles.iter_mut().find(|x| x.id == n.id) {
                    *x = n;
                }
                let r = grid::compact(&l.tiles.iter().map(Tile::rect).collect::<Vec<_>>(), None);
                l.apply(&r);
            });
            Ok(())
        });
    }

    fn library(&mut self) {
        self.dash.lib = Lib::Add;
        self.dialog("library", "Add a tile", "", "", false, |_| Ok(()));
        self.fill_library("");
    }

    pub fn pick_rule_metric(&mut self) {
        self.dash.lib = Lib::Rule;
        let d = self.ui.global::<Dialog>();
        self.page.rule_name = d.get_input();
        d.set_input("".into());
        d.set_title("Choose a measurement".into());
        d.set_kind("library".into());
        self.fill_library("");
    }

    fn fill_library(&mut self, q: &str) {
        let words: Vec<String> = q.to_lowercase().split_whitespace().map(Into::into).collect();
        let hit = |t: &str| {
            let t = t.to_lowercase();
            words.iter().all(|w| t.contains(w))
        };
        let head = |n: &str| LibItem { head: true, name: n.into(), ..Default::default() };
        let mut out: Vec<LibItem> = vec![];
        if self.dash.lib == Lib::Add {
            let s: Vec<LibItem> = SPECIAL.iter().filter(|s| hit(&format!("{} {}", s.0, s.1))).map(|s| LibItem { id: format!("!{}", s.2).into(), name: s.0.into(), device: s.1.into(), ..Default::default() }).collect();
            if !s.is_empty() {
                out.push(head("Lists and grids"));
                out.extend(s);
            }
        }
        let picks = &self.dash.picks;
        let pick = matches!(self.dash.lib, Lib::Pick(_));
        view::read(|v| {
            for c in [Cat::Cpu, Cat::Gpu, Cat::Memory, Cat::Storage, Cat::Network, Cat::Sensors, Cat::Other] {
                let mut l: Vec<&Info> = v
                    .store
                    .infos()
                    .iter()
                    .filter(|i| i.cat == c && !self.cfg.hidden_sensors.contains(&i.id))
                    // Dozens of single threads would bury the rest; a search still finds them.
                    .filter(|i| !words.is_empty() || !(i.id.starts_with("cpu.t") || i.id.starts_with("cpu.c")) || i.id == "cpu.temp" || i.id == "cpu.threads" || i.id == "cpu.cores")
                    .filter(|i| hit(&format!("{} {} {}", i.name, i.device, c.name())))
                    .collect();
                l.sort_by_key(|i| i.missing.is_some());
                if !l.is_empty() {
                    out.push(head(c.name()));
                }
                out.extend(l.into_iter().map(|i| LibItem {
                    id: i.id.as_str().into(),
                    name: i.name.as_str().into(),
                    device: i.device.as_str().into(),
                    cat: if pick && picks.iter().any(|p| v.store.resolve(p) == i.id) { "on" } else { "" }.into(),
                    value: v.store.text(&i.id).into(),
                    missing: i.missing.clone().unwrap_or_default().into(),
                    head: false,
                }));
            }
        });
        self.ui.global::<Dialog>().set_library(model(out));
    }

    fn choose(&mut self, id: &str) {
        match self.dash.lib {
            Lib::Add => {
                let t = |kind, w, h, m: &[&str]| Tile { kind, w, h, metrics: m.iter().map(|s| s.to_string()).collect(), ..Default::default() };
                let unit = self.info(id).map(|i| i.unit);
                let new = match id {
                    "!processes" => t(Kind::Processes, 12, 18, &[]),
                    "!cores" => t(Kind::Cores, 6, 11, &["cpu.threads"]),
                    i if i.starts_with("!top") => t(Kind::Top, 4, 10, &[&i[1..]]),
                    "net.down" | "net.up" => t(Kind::Multi, 4, 9, &["net.down", "net.up"]),
                    i if matches!(unit, Some(Unit::Count | Unit::Seconds | Unit::Health)) => t(Kind::Number, 3, 5, &[i]),
                    "mem.usage" | "gpu.vram" => t(Kind::Meter, 4, 9, &[id]),
                    i => t(Kind::Area, 4, 9, &[i]),
                };
                self.ui.global::<Dialog>().set_kind("".into());
                self.add_tile(new);
            }
            Lib::Pick(_) => {
                let same = |p: &String| view::read(|v| v.store.resolve(p) == id);
                match self.dash.picks.iter().position(same) {
                    Some(i) => drop(self.dash.picks.remove(i)),
                    None if self.dash.picks.len() >= 8 => return self.ui.global::<Dialog>().set_error("A tile can show up to eight metrics.".into()),
                    None => self.dash.picks.push(id.into()),
                }
                let m = self.ui.global::<Dialog>().get_library();
                for i in 0..m.row_count() {
                    let mut r = m.row_data(i).unwrap();
                    if r.id == id {
                        r.cat = if r.cat == "on" { "" } else { "on" }.into();
                        m.set_row_data(i, r);
                    }
                }
                self.ui.global::<Dialog>().set_error("".into());
            }
            Lib::Rule => {
                self.page.rule_metric = id.into();
                self.back_to_rule();
            }
        }
    }

    pub fn dialog_closed(&mut self) {
        let d = self.ui.global::<Dialog>();
        if d.get_kind() == "library" && self.dash.lib == Lib::Rule {
            return self.back_to_rule();
        }
        d.set_kind("".into());
        self.accept = None;
    }
}

pub fn callbacks(ui: &App) {
    let g = Grid::get(ui);
    g.on_pick_layout(|i| {
        with(move |s| {
            if let Some(n) = s.cfg.layout_names().get(i as usize).cloned() {
                s.use_layout(&n);
            }
        })
    });
    g.on_edit(|| with(|s| s.edit()));
    g.on_done(|| with(|s| s.end_edit(true)));
    g.on_cancel(|| with(|s| s.end_edit(false)));
    g.on_undo(|| with(|s| s.step(true)));
    g.on_redo(|| with(|s| s.step(false)));
    g.on_add(|| with(|s| s.library()));
    g.on_open(|id| with(move |s| s.open_tile(id)));
    g.on_resized(|w| {
        with(move |s| {
            let was = s.dash.width < NARROW;
            let first = s.dash.width == 0.0;
            s.dash.width = w;
            if first || was != (w < NARROW) {
                s.show_tiles();
            }
        })
    });
    g.on_at(|x, y, px, py| {
        STATE.with(|s| s.try_borrow().ok().and_then(|s| s.as_ref()?.hit(x, y, px, py))).map_or(-1_000_000, |(id, part)| if part == 1 { -(id as i32) } else { id as i32 })
    });
    g.on_down(|x, y, px, py| with(move |s| s.down(x, y, px, py)));
    g.on_move(|x, y, px, py| with(move |s| s.drag(x, y, px, py)));
    g.on_up(|| with(|s| s.drop_tile()));
    g.on_key(|k| with(move |s| s.grid_key(&k)));
    g.on_menu(|id, w| with(move |s| s.tile_menu(id, &w)));
    let d = Dialog::get(ui);
    d.on_filter(|q| with(move |s| s.fill_library(&q)));
    d.on_choose(|id| with(move |s| s.choose(&id)));
    d.on_t_colored(|c| {
        with(move |s| {
            let d = s.ui.global::<Dialog>();
            d.set_t_auto(c.is_empty());
            if !c.is_empty() {
                d.set_t_color(color(&c));
            }
        })
    });
}
