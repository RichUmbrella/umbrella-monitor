//! Connects the interface to the readings and to the actions.
mod dash;
mod mini;
mod pages;
mod procs;
mod table;
mod tray;
mod view;

use crate::config::{self, Config};
use crate::os::apps::{Group, Index};
use crate::sys::procs::Proc;
use crate::sys::sampler::{self, now, Cmd, HwFacts, Snapshot};
use crate::{alerts, diagnostics, fmt, history};
use crate::{Api, App, Dialog, Kv, MenuLine, Prefs, Tables, Theme};
use slint::winit_030::{winit, EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, Global, Image, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

type Res = Result<(), String>;
type Accept = Rc<dyn Fn(&mut State) -> Res>;

pub const PAGES: usize = 11;
pub const TABLES: [&str; 6] = ["procs", "details", "users", "services", "startup", "apps"];

pub struct State {
    pub ui: App,
    pub cfg: Config,
    pub cmd: Sender<Cmd>,
    pub hw: Arc<HwFacts>,
    pub procs: Vec<Proc>,
    pub groups: Vec<Group>,
    pub apps: Index,
    icons: HashMap<String, Image>,
    users: RefCell<HashMap<u32, Arc<str>>>,
    sessions: Vec<crate::os::users::Session>,
    tables: HashMap<&'static str, table::Table>,
    query: String,
    ram: f64,
    uptime: f64,
    hz: f64,
    /// Programs the user ended from here, so an alert does not call that unexpected.
    ended: HashSet<String>,
    seen: HashSet<String>,
    accept: Option<Accept>,
    toast_do: Option<Accept>,
    toast_timer: slint::Timer,
    save_timer: slint::Timer,
    visible: bool,
    dash: dash::Dash,
    page: pages::State,
    minis: Vec<mini::Mini>,
    tray: Option<tray::Handle>,
    recorder: history::Recorder,
    mem: diagnostics::MemTrack,
    alerts: Vec<alerts::State>,
    paused: bool,
}

thread_local! { static STATE: RefCell<Option<State>> = const { RefCell::new(None) }; }

/// Run something with the application state. If the state is busy, it runs right after.
pub fn with(f: impl FnOnce(&mut State) + 'static) {
    STATE.with(|s| match s.try_borrow_mut() {
        Ok(mut s) => {
            if let Some(s) = s.as_mut() {
                f(s)
            }
        }
        Err(_) => slint::Timer::single_shot(Duration::ZERO, move || with(f)),
    });
}

/// Do slow work on another thread, then come back with the result.
pub fn bg<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(&mut State, T) + Send + 'static) {
    let r = std::thread::Builder::new().stack_size(1 << 20).spawn(move || {
        let v = work();
        let _ = slint::invoke_from_event_loop(move || with(move |s| done(s, v)));
    });
    if let Err(e) = r {
        eprintln!("could not start a background task: {e}");
    }
}

pub fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

pub fn kv(v: Vec<(String, String)>) -> Vec<Kv> {
    v.into_iter().map(|(k, v)| Kv { k: k.into(), v: v.into() }).collect()
}

pub fn strings<S: AsRef<str>>(v: impl IntoIterator<Item = S>) -> ModelRc<SharedString> {
    model(v.into_iter().map(|s| s.as_ref().into()).collect())
}

pub fn color(s: &str) -> slint::Color {
    let n = u32::from_str_radix(s.trim_start_matches('#'), 16).unwrap_or(0x58C7FF);
    slint::Color::from_argb_encoded(0xff000000 | n)
}

pub fn hex(c: slint::Color) -> String {
    format!("#{:02X}{:02X}{:02X}", c.red(), c.green(), c.blue())
}

pub fn at<T: Copy>(v: &[T], i: i32) -> T {
    v[(i.max(0) as usize).min(v.len() - 1)]
}

pub fn index<T: PartialOrd>(v: &[T], x: T) -> i32 {
    v.iter().position(|y| *y >= x).unwrap_or(v.len() - 1) as i32
}

impl State {
    pub fn image(&mut self, name: &str) -> Image {
        if let Some(i) = self.icons.get(name) {
            return i.clone();
        }
        let i = self.apps.icon(name).and_then(|p| load_icon(&p, self.dark())).unwrap_or_default();
        self.icons.insert(name.into(), i.clone());
        i
    }

    pub fn save_soon(&self) {
        self.save_timer.start(slint::TimerMode::SingleShot, Duration::from_millis(700), || with(|s| s.save()));
    }

    pub fn save(&mut self) {
        self.save_timer.stop();
        if let Err(e) = config::save(&config::path(), &self.cfg) {
            self.toast(&format!("Settings could not be saved: {e}"));
        }
    }

    pub fn toast(&mut self, m: &str) {
        self.show_toast(m, "", None);
    }

    pub fn toast_with(&mut self, m: &str, action: &str, f: impl Fn(&mut State) + 'static) {
        self.show_toast(m, action, Some(Rc::new(move |s: &mut State| { f(s); Ok(()) })));
    }

    fn show_toast(&mut self, m: &str, action: &str, f: Option<Accept>) {
        let a = self.ui.global::<Api>();
        a.set_toast(m.into());
        a.set_toast_action(action.into());
        let secs = if f.is_some() { 10 } else { 4 + m.len() as u64 / 40 };
        self.toast_do = f;
        self.toast_timer.start(slint::TimerMode::SingleShot, Duration::from_secs(secs), || with(|s| s.ui.global::<Api>().set_toast("".into())));
    }

    /// Open a dialog. `f` runs on OK; an error keeps the dialog open and is shown in it.
    pub fn dialog(&mut self, kind: &str, title: &str, body: &str, ok: &str, danger: bool, f: impl Fn(&mut State) -> Res + 'static) {
        let d = self.ui.global::<Dialog>();
        if !["name", "tile", "rule"].contains(&kind) {
            d.set_input("".into());
        }
        d.set_flag(false);
        d.set_title(title.into());
        d.set_body(body.into());
        d.set_ok(ok.into());
        d.set_danger(danger);
        d.set_error("".into());
        d.set_kind(kind.into());
        self.accept = Some(Rc::new(f));
    }

    pub fn ask_name(&mut self, title: &str, now: &str, ok: &str, f: impl Fn(&mut State, String) -> Res + 'static) {
        self.ui.global::<Dialog>().set_input(now.into());
        self.dialog("name", title, "", ok, false, move |s| {
            let n = s.ui.global::<Dialog>().get_input().trim().to_string();
            if n.is_empty() { Err("Enter a name.".into()) } else { f(s, n) }
        });
    }

    pub fn copy(&mut self, t: &str) {
        let (ui, t) = (self.ui.as_weak(), SharedString::from(t));
        slint::Timer::single_shot(Duration::ZERO, move || if let Some(u) = ui.upgrade() { u.invoke_copy_text(t) });
        self.toast("Copied.");
    }

    pub fn page(&self) -> i32 {
        self.ui.global::<Api>().get_page()
    }

    pub fn send_watch(&self) {
        let mut v = self.cfg.watched.clone();
        for r in self.cfg.rules.iter().filter(|r| r.enabled) {
            if let Some(n) = r.target.strip_prefix("proc.").and_then(|n| n.rsplit_once('.')) {
                v.push(n.0.into());
            }
        }
        v.sort();
        v.dedup();
        let _ = self.cmd.send(Cmd::Watch(v));
    }

    /// Hand rows to a table and tidy its selection.
    pub fn finish(&mut self, t: &'static str, lines: Vec<table::Line>) {
        let tb = self.tables.get_mut(t).unwrap();
        let count = if t == "procs" && self.cfg.view == "groups" { self.procs.iter().filter(|p| self.cfg.show_kernel || !p.kernel).count() } else { lines.len() };
        let keys: HashSet<&str> = lines.iter().map(|l| l.key.as_str()).collect();
        tb.selected.retain(|k| keys.contains(k.as_str()));
        let sel = tb.selected.len();
        tb.lines.put(lines);
        let row = tb.cursor_row().map_or(-1, |r| r as i32);
        let g = self.ui.global::<Tables>();
        if t == self.current_table() {
            g.set_count(count as i32);
            g.set_selected(sel as i32);
            g.set_cursor(row);
        }
    }

    pub fn current_table(&self) -> &'static str {
        match self.page() {
            4 => "startup",
            5 => "users",
            6 => "details",
            7 => "services",
            8 => "apps",
            _ => "procs",
        }
    }

    pub fn show_columns(&mut self, t: &'static str) {
        let tb = &self.tables[t];
        let mut x = 0.0;
        let cols: Vec<crate::Column> = tb
            .shown()
            .map(|c| {
                let d = table::def(t, &c.id).unwrap();
                x += c.w;
                crate::Column { id: d.id.into(), title: d.title.into(), x: x - c.w, w: c.w, left: d.left, total: "".into() }
            })
            .collect();
        let g = self.ui.global::<Tables>();
        let old = match t {
            "procs" => g.get_procs_cols(),
            "details" => g.get_details_cols(),
            "users" => g.get_users_cols(),
            "services" => g.get_services_cols(),
            "startup" => g.get_startup_cols(),
            _ => g.get_apps_cols(),
        };
        // In place where possible: a new model would replace the heading that is being dragged.
        let same = old.row_count() == cols.len();
        if same {
            cols.iter().enumerate().for_each(|(i, c)| old.set_row_data(i, c.clone()));
        }
        let m = if same { old } else { model(cols) };
        match t {
            "procs" => g.set_procs_cols(m),
            "details" => g.set_details_cols(m),
            "users" => g.set_users_cols(m),
            "services" => g.set_services_cols(m),
            "startup" => g.set_startup_cols(m),
            _ => g.set_apps_cols(m),
        }
        if t == self.current_table() {
            g.set_sort_col(tb.sort.0.as_str().into());
            g.set_sort_down(tb.sort.1);
        }
    }

    /// Fill the page that is open; hidden pages cost nothing.
    pub fn refresh_page(&mut self) {
        match self.page() {
            0 => self.refresh_dash(),
            1 => self.refresh_procs(),
            4 => self.refresh_startup(),
            5 => self.refresh_users(),
            6 => self.refresh_details(),
            7 => self.refresh_services(),
            8 => self.refresh_apps(),
            _ => {}
        }
    }

    pub fn go(&mut self, page: i32) {
        let page = page.clamp(0, PAGES as i32 - 1);
        if self.dash.edit.is_some() && page != 0 {
            self.toast("Finish customizing first, with Done or Cancel.");
            return;
        }
        let a = self.ui.global::<Api>();
        // A search belongs to the page it was typed on, except between the process lists.
        let list = |p| [0, 1, 5, 6].contains(&p);
        let old = a.get_page();
        if old != page && !(list(old) && list(page)) && !self.query.is_empty() {
            self.query.clear();
            a.set_search("".into());
        }
        a.set_page(page);
        let t = self.current_table();
        self.show_columns(t);
        self.ui.global::<crate::Pages>().set_error("".into());
        self.open_page(page);
        self.refresh_page();
    }

    fn set_visible(&mut self, on: bool) {
        if self.visible != on {
            self.visible = on;
            self.apply_background();
            if on {
                let _ = self.cmd.send(Cmd::Refresh);
                self.refresh_page();
            }
        }
    }

    pub fn apply_background(&self) {
        let hidden = !self.visible;
        let _ = self.cmd.send(Cmd::Background(hidden && self.cfg.background != "full"));
        let _ = self.cmd.send(Cmd::Pause(self.paused || (hidden && self.minis.is_empty() && self.cfg.background == "paused")));
    }

    fn pause(&mut self, on: bool) {
        self.paused = on;
        self.ui.global::<Api>().set_paused(on);
        self.apply_background();
        self.update_tray();
    }

    fn on_snapshot(&mut self, s: Snapshot) {
        let first = self.hw.threads == 0;
        if !Arc::ptr_eq(&self.hw, &s.hw) {
            self.hw = s.hw.clone();
            view::write(|v| v.store.system_disk = s.hw.system_disk.clone());
        }
        let grew = view::write(|v| {
            let n = v.store.infos().len();
            v.store.push(s.time, &s.infos, &s.values);
            v.store.infos().len() != n
        });
        view::read(|v| {
            self.ram = v.store.info("mem.used").and_then(|i| i.max).unwrap_or(1.0) as f64;
            self.uptime = v.store.latest("sys.uptime").unwrap_or(0.0) as f64;
        });
        if first {
            self.ui.global::<Api>().set_cores(strings((0..self.hw.threads).map(|i| format!("cpu.t{i}"))));
        }
        if grew {
            self.show_tiles();
            self.show_sensors();
            if self.page() == 2 {
                self.show_perf();
            }
        }
        let fresh = s.procs.is_some();
        if let Some(p) = s.procs {
            self.procs = p;
            self.groups = crate::os::apps::group(&self.procs, &self.apps);
            let gs = &self.groups;
            let ps = &self.procs;
            self.mem.feed(s.time, gs.iter().filter(|g| g.key != "kernel").map(|g| (g.key.clone(), g.name.clone(), g.members.iter().map(|&i| ps[i].mem).sum())));
        }
        self.check_alerts(s.time, fresh);
        self.record(s.time);
        if self.visible {
            if fresh && (self.page() < 2 || self.page() == 5 || self.page() == 6) {
                self.refresh_page();
            }
            self.page_tick(s.time);
            let a = self.ui.global::<Api>();
            a.set_tick(a.get_tick() + 1);
        }
        self.minis.iter().for_each(|m| m.tick());
        self.update_tray();
    }

    fn table_act(&mut self, t: &str, id: &str) {
        let t = TABLES.into_iter().find(|x| *x == t).unwrap_or("procs");
        match t {
            "services" if ["start", "stop", "restart", "enable", "disable"].contains(&id) => self.service_do(id),
            "startup" if id == "toggle" => self.start_toggle(),
            "startup" if id == "remove" => self.start_remove(),
            "services" | "startup" | "apps" => {}
            _ => self.proc_act(t, id),
        }
    }

    fn row_menu(&mut self, t: &'static str) {
        if ["services", "startup", "apps"].contains(&t) {
            self.page_menu(t)
        } else {
            self.proc_menu(t)
        }
    }

    fn table_key(&mut self, t: &'static str, k: &str) {
        let tb = self.tables.get_mut(t).unwrap();
        let n = tb.lines.row_count();
        if n == 0 {
            return;
        }
        let cur = tb.cursor_row();
        let to = |i: usize| Some(i.min(n - 1));
        let go = match k {
            "up" => to(cur.map_or(0, |c| c.saturating_sub(1))),
            "down" => to(cur.map_or(0, |c| c + 1)),
            "pgup" => to(cur.unwrap_or(0).saturating_sub(15)),
            "pgdn" => to(cur.unwrap_or(0) + 15),
            "home" => Some(0),
            "end" => Some(n - 1),
            _ => None,
        };
        if let Some(i) = go {
            return self.press(t, i, false, false, false);
        }
        match (k, cur) {
            ("all", _) => {
                let all = tb.lines.with(|l| l.iter().map(|l| l.key.clone()).collect());
                tb.selected = all;
                self.refresh_page();
            }
            ("left" | "right", Some(c)) => {
                let (group, open) = tb.lines.with(|l| (l[c].group, l[c].open));
                if group && open == (k == "left") {
                    self.toggle(t, c);
                }
            }
            ("enter", Some(c)) => self.open_row(t, c),
            ("delete", _) if !tb.selected.is_empty() => self.table_act(t, "end"),
            ("menu", _) => self.row_menu(t),
            _ => {}
        }
    }

    fn press(&mut self, t: &'static str, i: usize, ctrl: bool, shift: bool, right: bool) {
        self.tables.get_mut(t).unwrap().press(i, ctrl, shift, right);
        match t {
            "services" => self.pick_service(),
            "startup" => self.pick_startup(),
            _ => {}
        }
        self.refresh_page();
        if right {
            self.row_menu(t);
        }
    }

    fn toggle(&mut self, t: &'static str, i: usize) {
        let tb = self.tables.get_mut(t).unwrap();
        if let Some(k) = tb.lines.key(i) {
            if !tb.open.remove(&k) {
                tb.open.insert(k);
            }
            self.refresh_page();
        }
    }

    fn open_row(&mut self, t: &'static str, i: usize) {
        if ["services", "startup", "apps"].contains(&t) {
            return;
        }
        if self.tables[t].lines.with(|l| l.get(i).is_some_and(|l| l.group)) {
            self.toggle(t, i)
        } else {
            self.proc_act(t, "props")
        }
    }

    fn keep_table(&mut self, t: &'static str) {
        let tb = &self.tables[t];
        self.cfg.columns.insert(t.into(), tb.cols.clone());
        self.cfg.sort.insert(t.into(), tb.sort.clone());
        self.save_soon();
        self.show_columns(t);
    }

    fn window(&mut self, what: &str) {
        use winit::window::ResizeDirection::*;
        let w = self.ui.window();
        let resize = |d| {
            w.with_winit_window(|w| w.drag_resize_window(d));
        };
        match what {
            "drag" => {
                w.with_winit_window(|w| w.drag_window());
            }
            "min" if self.cfg.minimize_to_tray && self.tray.is_some() => self.hide(),
            "min" => w.set_minimized(true),
            "max" => w.set_maximized(!w.is_maximized()),
            "close" => self.close(),
            "quit" => self.quit(),
            "sidebar" => {
                self.cfg.sidebar_small = self.ui.global::<Api>().get_sidebar_small();
                self.save_soon();
            }
            "resize-n" => resize(North),
            "resize-s" => resize(South),
            "resize-w" => resize(West),
            "resize-e" => resize(East),
            "resize-nw" => resize(NorthWest),
            "resize-ne" => resize(NorthEast),
            "resize-sw" => resize(SouthWest),
            "resize-se" => resize(SouthEast),
            _ => {}
        }
    }

    fn hide(&mut self) {
        self.set_visible(false);
        let ui = self.ui.as_weak();
        slint::Timer::single_shot(Duration::ZERO, move || if let Some(u) = ui.upgrade() { let _ = u.hide(); });
    }

    /// Without a tray there would be no way back, so closing then really closes.
    fn close(&mut self) {
        if self.cfg.close_to_tray && self.tray.is_some() {
            self.hide();
        } else if self.minis.is_empty() {
            self.quit();
        } else {
            self.hide();
        }
    }

    fn quit(&mut self) {
        self.keep_minis();
        self.save();
        let _ = slint::quit_event_loop();
    }

    pub fn show(&mut self) {
        self.set_visible(true);
        let ui = self.ui.as_weak();
        slint::Timer::single_shot(Duration::ZERO, move || {
            let Some(u) = ui.upgrade() else { return };
            let _ = u.show();
            hook(&u);
            u.window().set_minimized(false);
            u.window().with_winit_window(|w| w.focus_window());
        });
    }

    pub fn apply_theme(&mut self) {
        let dark = match self.cfg.theme.as_str() {
            "light" => false,
            "system" => self.page.system_dark,
            _ => true,
        };
        theme(&self.ui.global::<Theme>(), &self.cfg, dark);
        self.ui.invoke_set_scheme(dark);
        for m in &self.minis {
            m.theme(&self.cfg, dark);
        }
        // Single-colour icons follow the theme.
        self.icons.clear();
    }

    pub fn dark(&self) -> bool {
        self.ui.global::<Theme>().get_dark()
    }
}

/// KDE's single-colour icons are drawn in near-black and meant to be recoloured.
fn load_icon(p: &std::path::Path, dark: bool) -> Option<Image> {
    if dark && p.extension().is_some_and(|e| e == "svg") {
        let t = std::fs::read_to_string(p).ok()?;
        if t.contains("ColorScheme-Text") {
            return Image::load_from_svg_data(t.replace("#232629", "#f4f5f7").replace("#232627", "#f4f5f7").as_bytes()).ok();
        }
    }
    Image::load_from_path(p).ok()
}

fn theme(t: &Theme, c: &Config, dark: bool) {
    t.set_dark(dark);
    t.set_accent(color(&c.accent));
    t.set_radius(c.radius);
    t.set_fs(c.font);
    t.set_compact(c.compact);
    t.set_motion(c.animations);
}

/// The user's own scale on top of the desktop's.
fn rescale(w: &slint::Window, scale: f32) {
    if let Some(native) = w.with_winit_window(|w| w.scale_factor() as f32) {
        if (w.scale_factor() - native * scale).abs() > 0.001 {
            w.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: native * scale });
            let s = w.size().to_logical(native * scale);
            w.dispatch_event(slint::platform::WindowEvent::Resized { size: s });
        }
    }
}

/// Follow what the desktop does with the window. Its native window is new after each hide.
fn hook(ui: &App) {
    ui.window().on_winit_window_event(|w, e| {
        use winit::event::WindowEvent::*;
        if matches!(e, Resized(_) | ScaleFactorChanged { .. } | Focused(_) | Occluded(_)) {
            let (max, size, min) = (w.is_maximized(), w.size().to_logical(w.scale_factor()), w.with_winit_window(|w| w.is_minimized()).flatten().unwrap_or(false));
            let occluded = matches!(e, Occluded(true));
            // After the toolkit handled the event itself.
            slint::Timer::single_shot(Duration::ZERO, move || {
                with(move |s| {
                    s.ui.global::<Api>().set_maximized(max);
                    s.cfg.maximized = max;
                    if !max && size.width >= 640.0 && size.height >= 420.0 {
                        // Kept in the desktop's units, so it does not grow with the interface scale.
                        (s.cfg.width, s.cfg.height) = (size.width * s.cfg.scale, size.height * s.cfg.scale);
                    }
                    if s.ui.window().is_visible() {
                        s.set_visible(!min && !occluded);
                    }
                    let (ui, k) = (s.ui.as_weak(), s.cfg.scale);
                    slint::Timer::single_shot(Duration::ZERO, move || if let Some(u) = ui.upgrade() { rescale(u.window(), k) });
                })
            });
        }
        EventResult::Propagate
    });
    let (w, k) = (ui.as_weak(), STATE.with(|s| s.try_borrow().ok().and_then(|s| s.as_ref().map(|s| s.cfg.scale)).unwrap_or(1.0)));
    slint::Timer::single_shot(Duration::ZERO, move || if let Some(u) = w.upgrade() { rescale(u.window(), k) });
}

pub const APP_ID: &str = "umbrella-monitor";

pub fn run(minimized: bool) -> Result<(), Box<dyn std::error::Error>> {
    use winit::platform::{wayland::WindowAttributesExtWayland, x11::WindowAttributesExtX11};
    let (cfg, problem) = config::load(&config::path());
    slint::BackendSelector::new()
        .with_winit_window_attributes_hook(|a| {
            // The app id lets the desktop match the window with its launcher and icon.
            let a = WindowAttributesExtWayland::with_name(a, APP_ID, APP_ID);
            WindowAttributesExtX11::with_name(a, APP_ID, APP_ID)
        })
        .select()?;
    let ui = App::new()?;
    view::bind(&ui.global::<Api>());
    view::write(|v| v.store.keep = cfg.keep_minutes as f64 * 60.0);
    let cmd = sampler::start(cfg.interval, cfg.slow, |s| {
        let _ = slint::invoke_from_event_loop(move || with(move |st| st.on_snapshot(s)));
    });
    let _ = cmd.send(Cmd::Ping(cfg.ping.clone()));
    let min = minimized || cfg.start_minimized;
    let mut st = State {
        cmd,
        hw: Default::default(),
        procs: vec![],
        groups: vec![],
        apps: Index::load(),
        icons: HashMap::new(),
        users: Default::default(),
        sessions: vec![],
        tables: TABLES.iter().map(|t| (*t, table::Table::new(t, &cfg))).collect(),
        query: String::new(),
        ram: 1.0,
        uptime: 0.0,
        // SAFETY: sysconf only reads a constant.
        hz: unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64,
        ended: HashSet::new(),
        seen: HashSet::new(),
        accept: None,
        toast_do: None,
        toast_timer: Default::default(),
        save_timer: Default::default(),
        visible: true,
        dash: Default::default(),
        page: Default::default(),
        minis: vec![],
        tray: tray::start(),
        recorder: history::Recorder::new(history::dir()),
        mem: Default::default(),
        alerts: vec![],
        paused: false,
        ui: ui.clone_strong(),
        cfg,
    };
    let g = ui.global::<Tables>();
    let rows = |t: &str| ModelRc::from(st.tables[t].lines.clone() as Rc<dyn Model<Data = crate::Row>>);
    g.set_procs(rows("procs"));
    g.set_details(rows("details"));
    g.set_users(rows("users"));
    g.set_services(rows("services"));
    g.set_startup(rows("startup"));
    g.set_apps(rows("apps"));
    g.set_view(["groups", "tree", "flat"].iter().position(|v| *v == st.cfg.view).unwrap_or(0) as i32);
    g.set_kernel(st.cfg.show_kernel);
    if !st.cfg.remember_layout {
        st.cfg.layout = "Standard".into();
    }
    st.page.system_dark = ui.get_system_dark();
    for t in TABLES {
        st.show_columns(t);
    }
    st.ui.global::<Api>().set_sidebar_small(st.cfg.sidebar_small);
    st.start_dash();
    st.start_pages();
    st.apply_theme();
    st.send_watch();
    if let Some(p) = problem {
        st.toast(&p);
    }
    // Hidden only when there is a tray to come back from.
    let hidden = min && st.tray.is_some();
    let (w, h, max) = if st.cfg.restore_window { (st.cfg.width, st.cfg.height, st.cfg.maximized) } else { (1440.0, 900.0, false) };
    let minis = std::mem::take(&mut st.cfg.minis);
    if hidden {
        st.visible = false;
        st.apply_background();
    }
    STATE.with(|s| *s.borrow_mut() = Some(st));
    callbacks(&ui);
    dash::callbacks(&ui);
    pages::callbacks(&ui);
    ui.window().on_close_requested(|| {
        with(|s| s.close());
        slint::CloseRequestResponse::KeepWindowShown
    });
    if !hidden {
        ui.show()?;
        fit(&ui, w, h, max);
        hook(&ui);
        if min {
            ui.window().set_minimized(true);
        }
    }
    with(move |s| minis.into_iter().for_each(|m| s.open_mini(m)));
    serve();
    slint::run_event_loop_until_quit()?;
    // Dropped before the thread locals go away, or their destructors would meet each other.
    let st = STATE.with(|s| s.borrow_mut().take());
    drop(st);
    Ok(())
}

/// First size: what was saved, but never larger than the screen.
fn fit(ui: &App, w: f32, h: f32, max: bool) {
    ui.window().set_size(slint::LogicalSize::new(w, h));
    if max {
        ui.window().set_maximized(true);
        return;
    }
    // The screen is known only once the window exists, which is after the event loop starts.
    let ui = ui.clone_strong();
    let _ = slint::spawn_local(async move {
        let Ok(win) = ui.window().winit_window().await else { return };
        let Some(m) = win.current_monitor().or_else(|| win.available_monitors().next()) else { return };
        let r = m.size().to_logical::<f32>(m.scale_factor());
        if w > r.width * 0.96 || h > r.height * 0.92 {
            ui.window().set_size(slint::LogicalSize::new(w.min(r.width * 0.96), h.min(r.height * 0.92)));
        }
    });
}

struct Remote;

#[zbus::interface(name = "io.github.umbrellamonitor.App")]
impl Remote {
    fn show(&self) {
        let _ = slint::invoke_from_event_loop(|| with(|s| s.show()));
    }
    /// Page number, as in the sidebar.
    fn go(&self, page: i32) {
        let _ = slint::invoke_from_event_loop(move || with(move |s| { s.show(); s.go(page) }));
    }
}

const BUS: &str = "io.github.umbrellamonitor.App";

/// True when another copy is running; it has been asked to come forward.
pub fn already_running() -> bool {
    let Ok(c) = zbus::blocking::Connection::session() else { return false };
    c.call_method(Some(BUS), "/", Some(BUS), "Show", &()).is_ok()
}

fn serve() {
    let c = zbus::blocking::connection::Builder::session().and_then(|b| b.name(BUS)).and_then(|b| b.serve_at("/", Remote)).and_then(|b| b.build());
    match c {
        // It has to live as long as the program.
        Ok(c) => std::mem::forget(c),
        Err(e) => eprintln!("opening from a second launch will not work: {e}"),
    }
}

fn known(t: &str) -> &'static str {
    TABLES.into_iter().find(|x| *x == t).unwrap_or("procs")
}

fn callbacks(ui: &App) {
    let a = Api::get(ui);
    a.on_window(|w| with(move |s| s.window(&w)));
    a.on_go(|p| with(move |s| s.go(p)));
    a.on_pause(|p| with(move |s| s.pause(p)));
    a.on_open_mini(|| with(|s| s.open_mini(Default::default())));
    a.on_toast_closed(|| with(|s| s.ui.global::<Api>().set_toast("".into())));
    a.on_toast_clicked(|| {
        with(|s| {
            s.ui.global::<Api>().set_toast("".into());
            if let Some(f) = s.toast_do.take() {
                let _ = f(s);
            }
        })
    });
    a.on_searched(|q| {
        with(move |s| {
            s.query = q.trim().to_lowercase();
            // Pages without a searchable list lead to the process list.
            if ![0, 1, 4, 5, 6, 7].contains(&s.page()) || (s.page() == 0 && !s.dash.has_table) {
                let q = s.query.clone();
                if q.is_empty() {
                    return;
                }
                s.go(1);
                s.query = q;
                s.ui.global::<Api>().set_search(s.query.as_str().into());
            }
            s.refresh_page();
        })
    });

    let g = Tables::get(ui);
    g.on_sort(|t, c| {
        with(move |s| {
            let t = known(&t);
            s.tables.get_mut(t).unwrap().sort_by(&c);
            s.keep_table(t);
            s.refresh_page();
        })
    });
    g.on_size(|t, c, w| {
        with(move |s| {
            let t = known(&t);
            if let Some(c) = s.tables.get_mut(t).unwrap().cols.iter_mut().find(|x| c == x.id.as_str()) {
                c.w = w.clamp(60.0, 1200.0).round();
            }
            s.keep_table(t);
        })
    });
    g.on_shift(|t, c, dx| {
        with(move |s| {
            let t = known(&t);
            s.tables.get_mut(t).unwrap().shift(&c, dx);
            s.keep_table(t);
            s.refresh_page();
        })
    });
    g.on_columns(|t| {
        with(move |s| {
            let t = known(&t);
            let v = s.tables[t].cols.iter().map(|c| MenuLine { id: c.id.as_str().into(), title: table::def(t, &c.id).unwrap().title.into(), enabled: true, checked: c.on }).collect();
            s.ui.global::<Tables>().set_col_menu(model(v));
        })
    });
    g.on_show_column(|t, c| {
        with(move |s| {
            let t = known(&t);
            if let Some(c) = s.tables.get_mut(t).unwrap().cols.iter_mut().find(|x| c == x.id.as_str()) {
                c.on = !c.on;
            }
            s.keep_table(t);
            s.refresh_page();
        })
    });
    g.on_press(|t, i, c, sh, r| with(move |s| s.press(known(&t), i as usize, c, sh, r)));
    g.on_toggle(|t, i| with(move |s| s.toggle(known(&t), i as usize)));
    g.on_open(|t, i| with(move |s| s.open_row(known(&t), i as usize)));
    g.on_key(|t, k| with(move |s| s.table_key(known(&t), &k)));
    g.on_act(|t, id| with(move |s| s.table_act(&t, &id)));
    g.on_set_view(|v| {
        with(move |s| {
            s.cfg.view = at(&["groups", "tree", "flat"], v).into();
            s.ui.global::<Tables>().set_view(v);
            s.save_soon();
            s.refresh_page();
        })
    });
    g.on_set_kernel(|v| {
        with(move |s| {
            s.cfg.show_kernel = v;
            s.ui.global::<Tables>().set_kernel(v);
            s.save_soon();
            s.refresh_page();
        })
    });

    let d = Dialog::get(ui);
    d.on_close(|| with(|s| s.dialog_closed()));
    d.on_accept(|| {
        with(|s| {
            let Some(f) = s.accept.clone() else { return };
            let before = s.ui.global::<Dialog>().get_kind();
            match f(s) {
                Ok(()) => {
                    let d = s.ui.global::<Dialog>();
                    // Unless the action opened the next dialog.
                    if d.get_kind() == before {
                        d.set_kind("".into());
                    }
                }
                Err(e) => s.ui.global::<Dialog>().set_error(e.as_str().into()),
            }
        })
    });
    d.on_set_cpu(|i, v| with(move |s| s.ui.global::<Dialog>().get_cpus().set_row_data(i as usize, v)));
}
