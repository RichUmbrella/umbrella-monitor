//! Performance, hardware, services, startup, history, alerts and settings.
use super::table::{Line, Val};
use super::*;
use crate::alerts::{Event, Rule};
use crate::os::{hardware, portal, services, startup};
use crate::sys::Unit;
use crate::{AlertRow, Card, EventRow, FindingRow, HistGraph, Pages, PerfGraph, Pick, Section, Series};

#[derive(Default)]
pub struct State {
    pub system_dark: bool,
    cards: Vec<String>,
    card: String,
    span: usize,
    hw: Vec<hardware::Section>,
    hw_open: HashSet<String>,
    services: Vec<services::Service>,
    svc: Option<(String, bool)>,
    svc_filter: i32,
    entries: Vec<startup::Entry>,
    start: Option<String>,
    slow: f64,
    day: f64,
    pub rule_name: SharedString,
    pub rule_metric: String,
    hist_apps: Vec<history::AppUse>,
}

const SPANS: [(f64, &str); 6] = [(30.0, "30 seconds"), (60.0, "1 minute"), (300.0, "5 minutes"), (900.0, "15 minutes"), (3600.0, "1 hour"), (86400.0, "24 hours")];
const INTERVALS: [u32; 5] = [500, 1000, 2000, 5000, 10000];
const SLOW: [u32; 4] = [2, 5, 15, 60];
const KEEP: [u32; 3] = [5, 15, 60];
const DAYS: [u32; 5] = [1, 7, 30, 90, 365];
const HOURS: [f64; 5] = [1.0, 6.0, 24.0, 168.0, 720.0];
const THEMES: [&str; 3] = ["dark", "light", "system"];
const BACK: [&str; 3] = ["full", "reduced", "paused"];

fn icon(name: &str) -> Image {
    macro_rules! pick {
        ($($n:literal),*) => { match name { $($n => &include_bytes!(concat!("../../ui/icons/", $n, ".svg"))[..],)* _ => &include_bytes!("../../ui/icons/info.svg")[..] } };
    }
    let d = pick!("cpu", "gpu", "board", "memory", "disk", "display", "network", "usb", "audio", "battery", "sensor", "system");
    Image::load_from_svg_data(d).unwrap_or_default()
}

impl super::State {
    pub fn start_pages(&mut self) {
        self.page.span = 1;
        self.page.svc_filter = 0;
        let p = self.ui.global::<Prefs>();
        p.set_version(env!("CARGO_PKG_VERSION").into());
        p.set_path(config::path().to_string_lossy().replace(&*crate::os::home().to_string_lossy(), "~").into());
        self.apply_units();
        self.show_prefs();
        self.show_rules();
        self.show_events();
        self.show_record();
    }

    pub fn open_page(&mut self, page: i32) {
        match page {
            2 => self.show_perf(),
            3 => self.load_hardware(),
            4 => {
                self.page.entries = startup::list();
                self.pick_startup();
            }
            5 => bg(crate::os::users::sessions, |s, v| {
                s.sessions = v;
                s.refresh_page();
            }),
            7 => self.load_services(),
            8 => {
                self.load_history();
                self.findings();
            }
            9 => {
                self.show_rules();
                self.show_events();
            }
            10 => self.show_prefs(),
            _ => {}
        }
    }

    /// Slow-moving parts of the open page.
    pub fn page_tick(&mut self, t: f64) {
        if (t - self.page.day).abs() >= 60.0 {
            self.load_day();
        }
        if (t - self.page.slow).abs() < 15.0 {
            return;
        }
        self.page.slow = t;
        match self.page() {
            5 => self.open_page(5),
            7 if !self.ui.global::<Pages>().get_busy() => self.load_services(),
            8 => {
                self.load_history();
                self.findings();
            }
            _ => {}
        }
    }

    // ---- Performance

    pub fn open_card(&mut self, metric: &str) {
        let hit = self.make_cards().into_iter().find(|c| {
            let c = c.0.as_str();
            metric == c || metric.starts_with(&format!("{c}."))
        });
        match hit {
            Some(c) => {
                self.page.card = c.0;
                self.go(2);
            }
            None if metric.starts_with("sensor.") || metric.starts_with("battery.") || metric.starts_with("sys.") => self.go(3),
            None if metric.starts_with("fs.") || metric.starts_with("disk.") => {
                self.page.card = format!("disk.{}", self.hw.system_disk);
                self.go(2);
            }
            None => self.go(2),
        }
    }

    /// (id, title, subtitle, metric)
    fn make_cards(&self) -> Vec<(String, String, String, String)> {
        let h = &self.hw;
        let mut v = vec![("cpu".into(), "CPU".into(), h.cpu.clone(), "cpu.usage".into())];
        for (i, g) in h.gpus.iter().enumerate() {
            v.push((g.0.clone(), if h.gpus.len() > 1 { format!("GPU {}", i + 1) } else { "GPU".into() }, g.1.clone(), format!("{}.usage", g.0)));
        }
        v.push(("mem".into(), "Memory".into(), view::read(|v| v.store.info("mem.usage").map(|i| i.device.clone()).unwrap_or_default()), "mem.usage".into()));
        for d in &h.disks {
            let sys = if d.0 == h.system_disk { "System drive" } else { "Drive" };
            v.push((format!("disk.{}", d.0), sys.into(), if d.1.is_empty() { d.0.clone() } else { d.1.clone() }, format!("disk.{}.util", d.0)));
        }
        for n in h.nets.iter().filter(|n| view::read(|v| v.store.info(&format!("net.{}.down", n.0)).is_some())) {
            v.push((format!("net.{}", n.0), if n.2 { "Network" } else { "Virtual network" }.into(), if n.1.is_empty() { n.0.clone() } else { format!("{} ({})", n.1, n.0) }, format!("net.{}.down", n.0)));
        }
        v
    }

    pub fn show_perf(&mut self) {
        let cards = self.make_cards();
        let i = cards.iter().position(|c| c.0 == self.page.card).unwrap_or(0);
        let (id, title, sub, _) = cards[i].clone();
        self.page.card = id.clone();
        self.page.cards = cards.iter().map(|c| c.0.clone()).collect();
        let secs = SPANS[self.page.span].0;
        let col = |m: &str| color(&self.cfg.color(self.color_key(m)));
        let have = |m: &str| view::read(|v| v.store.info(m).is_some_and(|i| i.missing.is_none()));
        let p = self.ui.global::<Pages>();
        p.set_cards(model(cards.iter().map(|c| Card { id: c.0.as_str().into(), title: c.1.as_str().into(), sub: c.2.as_str().into(), src: format!("{}|60|||", c.3).into(), metric: c.3.as_str().into(), color: col(&c.3) }).collect()));
        p.set_card(i as i32);
        p.set_perf_title(title.into());
        p.set_perf_sub(sub.into());
        p.set_spans(strings(SPANS.iter().take(if self.cfg.record { 6 } else { 5 }).map(|s| s.1)));
        p.set_span(self.page.span as i32);

        let graph = |name: &str, ms: &[(&str, &str)]| {
            let ms: Vec<(String, &str)> = ms.iter().map(|(m, n)| (format!("{id}.{m}"), *n)).filter(|m| have(&m.0)).collect();
            let share = ms.iter().map(|m| m.0.as_str()).collect::<Vec<_>>().join(",");
            let first = ms.first()?.0.clone();
            let c = col(&first);
            Some(PerfGraph {
                title: name.into(),
                metrics: strings(ms.iter().map(|m| m.0.as_str())),
                src: format!("{first}|{secs}|||{share}").into(),
                series: model(ms.iter().enumerate().map(|(i, m)| Series { src: format!("{}|{secs}|||{share}", m.0).into(), name: m.1.into(), color: if i == 0 { c } else { c.mix(&slint::Color::from_rgb_u8(255, 255, 255), if self.dark() { 0.55 } else { 0.8 }) } }).collect()),
            })
        };
        let kind = id.split('.').next().unwrap();
        let graphs = match kind {
            "cpu" => vec![graph("Usage", &[("usage", "")]), graph("Temperature", &[("temp", "")]), graph("Average speed", &[("freq", "")]), graph("Power", &[("power", "")]), graph("Load, 1 minute", &[("load1", "")])],
            "mem" => vec![graph("Memory in use", &[("usage", "")]), graph("Swap", &[("swap", "")]), graph("Time spent waiting for memory", &[("pressure", "")])],
            "disk" => vec![graph("Active time", &[("util", "")]), graph("Transfer rate", &[("read", "Read"), ("write", "Write")]), graph("Response time", &[("latency", "")]), graph("Temperature", &[("temp", "")])],
            "net" => vec![graph("Transfer rate", &[("down", "Download"), ("up", "Upload")])],
            _ => vec![
                graph("Usage", &[("usage", "")]),
                graph("3D", &[("gfx", "")]),
                graph("Compute", &[("compute", "")]),
                graph("Video", &[("video", "")]),
                graph("Video encode", &[("enc", "")]),
                graph("Video decode", &[("dec", "")]),
                graph("Video memory", &[("vram", "")]),
                graph("Temperature", &[("temp", "")]),
                graph("Power", &[("power", "")]),
            ],
        };
        p.set_graphs(model(graphs.into_iter().flatten().take(9).collect()));

        let live: Vec<(&str, String)> = match kind {
            "cpu" => ["cpu.usage", "cpu.freq", "cpu.freqmax", "cpu.temp", "cpu.power", "sys.procs", "sys.threads", "cpu.load5", "sys.uptime"].map(|m| ("", m.to_string())).to_vec(),
            "mem" => ["used", "available", "cached", "swapused", "speed"].map(|m| ("", format!("mem.{m}"))).to_vec(),
            "disk" => ["util", "read", "write", "latency", "temp", "smart"].map(|m| ("", format!("{id}.{m}"))).to_vec(),
            "net" => vec![("", format!("{id}.down")), ("", format!("{id}.up")), ("", "net.rxtotal".into()), ("", "net.txtotal".into()), ("", "net.retrans".into()), ("", "net.ping".into()), ("", "net.loss".into())],
            _ => ["usage", "vramused", "temp", "hotspot", "memtemp", "power", "clock", "memclock", "fan"].map(|m| ("", format!("{id}.{m}"))).to_vec(),
        };
        let live = live.into_iter().filter(|m| have(&m.1)).map(|m| (view::read(|v| v.store.info(&m.1).map(|i| i.name.clone()).unwrap_or_default()), m.1)).collect();
        p.set_live(model(kv(live)));

        let name = id.split_once('.').map_or("", |x| x.1);
        let facts = match kind {
            "cpu" => {
                let mut r = vec![("Cores and threads".into(), format!("{} cores, {} threads", self.hw.cores, self.hw.threads))];
                r.extend(hardware::cpu_rows());
                r
            }
            "mem" => hardware::memory_rows(),
            "disk" => hardware::disk_rows(name),
            "net" => hardware::net_rows(name),
            _ => {
                let mut r = vec![];
                if let Some(g) = self.hw.gpus.iter().find(|g| g.0 == id) {
                    r.push(("Driver".into(), g.2.clone()));
                    r.push(("Video memory".into(), fmt::bytes(g.4)));
                    r.push(("PCI address".into(), g.3.clone()));
                }
                r.retain(|x: &(String, String)| !x.1.is_empty());
                r
            }
        };
        p.set_facts(model(kv(facts)));
        self.load_day();
    }

    /// Recorded values for graphs of the last 24 hours, if any are on screen.
    pub fn load_day(&mut self) {
        let perf = self.page() == 2 && self.page.span == 5;
        let tiles = self.cfg.record && self.cfg.get_layout(&self.cfg.layout).tiles.iter().any(|t| t.seconds as f64 > view::LIVE_MAX);
        self.page.day = now();
        if !(perf || (tiles && self.page() == 0)) {
            return;
        }
        let to = now();
        bg(move || history::load(&history::dir(), to - 86400.0, to), |_, h| view::write(|v| v.day = h));
    }

    // ---- Hardware

    fn load_hardware(&mut self) {
        let hw = self.hw.clone();
        self.page.hw = view::read(|v| hardware::all(&hw, &v.store));
        self.show_hardware();
    }

    fn show_hardware(&mut self) {
        let v = self.page.hw.iter().map(|s| Section { title: s.title.as_str().into(), icon: icon(s.icon), summary: s.summary.as_str().into(), open: self.page.hw_open.contains(&s.title), rows: model(kv(s.rows.clone())) }).collect();
        self.ui.global::<Pages>().set_hardware(model(v));
    }

    fn hardware_text(&self) -> String {
        let mut o = String::new();
        for s in &self.page.hw {
            o.push_str(&format!("{}\n{}\n", s.title, "-".repeat(s.title.len())));
            for (k, v) in &s.rows {
                o.push_str(&if v.is_empty() { format!("{k}\n") } else { format!("  {k}: {v}\n") });
            }
            o.push('\n');
        }
        o
    }

    // ---- Services

    fn load_services(&mut self) {
        bg(services::list, |s, r| {
            match r {
                Ok(v) => s.page.services = v,
                Err(e) => s.ui.global::<Pages>().set_error(e.as_str().into()),
            }
            if s.page() == 7 {
                s.refresh_services();
                s.show_service();
            }
        });
    }

    fn sorted(&self, t: &str, v: &mut [Line]) {
        let tb = &self.tables[t];
        let col = tb.shown().position(|c| c.id == tb.sort.0);
        v.sort_by(|a, b| {
            let o = match col {
                Some(c) => a.vals[c].cmp(&b.vals[c]),
                None => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            };
            if tb.sort.1 { o.reverse() } else { o }.then_with(|| a.name.cmp(&b.name))
        });
    }

    fn simple(&self, t: &str, key: String, name: &str, icon: Image, val: impl Fn(&str) -> Val) -> Line {
        let tb = &self.tables[t];
        Line { selected: tb.selected.contains(&key), key, name: name.into(), icon, depth: 0, group: false, open: false, pinned: false, state: "".into(), vals: tb.shown().map(|c| val(&c.id)).collect() }
    }

    pub fn refresh_services(&mut self) {
        let q = &self.query;
        let mut v: Vec<Line> = self
            .page
            .services
            .iter()
            .filter(|s| match self.page.svc_filter {
                1 => s.state == "active",
                2 => s.state == "inactive",
                3 => s.state == "failed",
                _ => true,
            })
            .filter(|s| q.is_empty() || s.name.to_lowercase().contains(q) || s.desc.to_lowercase().contains(q))
            .map(|s| {
                self.simple("services", format!("{}:{}", if s.user { "u" } else { "s" }, s.name), &s.name, Image::default(), |c| match c {
                    "status" => Val::Text(state_text(&s.state).into()),
                    "enabled" => Val::Dim(enabled_text(&s.enabled).into()),
                    "scope" => Val::Dim(if s.user { "You" } else { "System" }.into()),
                    _ => Val::Dim(s.desc.as_str().into()),
                })
            })
            .collect();
        self.sorted("services", &mut v);
        self.finish("services", v);
    }

    pub fn pick_service(&mut self) {
        let k = self.tables["services"].cursor.clone();
        self.page.svc = k.and_then(|k| k.split_once(':').map(|(u, n)| (n.to_string(), u == "u")));
        self.show_service();
    }

    fn show_service(&mut self) {
        let Some((name, user)) = self.page.svc.clone() else { return };
        let Some(s) = self.page.services.iter().find(|s| s.name == name && s.user == user) else { return };
        let p = self.ui.global::<Pages>();
        p.set_svc_name(name.as_str().into());
        p.set_svc_active(["active", "activating", "reloading"].contains(&s.state.as_str()));
        p.set_svc_enabled(s.enabled.starts_with("enabled"));
        // Static and generated services have no switch of their own.
        p.set_svc_can_enable(["enabled", "disabled", "enabled-runtime"].contains(&s.enabled.as_str()));
        let id = (name.clone(), user);
        bg(
            move || (services::details(&name, user), services::logs(&name, user)),
            move |s, (d, l)| {
                if s.page.svc.as_ref() == Some(&id) {
                    let p = s.ui.global::<Pages>();
                    p.set_svc_facts(model(kv(d)));
                    p.set_svc_log(if l.trim().is_empty() { "No log entries that you may read.".into() } else { l.into() });
                }
            },
        );
    }

    pub fn service_do(&mut self, op: &str) {
        let Some((name, user)) = self.page.svc.clone() else { return };
        let stop = op == "stop";
        let title = format!("{} {name}?", if stop { "Stop" } else { "Restart" });
        // Stopping your own helper is easy to undo; the system's can take the desktop with it.
        let core = ["dbus", "dbus-broker", "systemd-logind", "display-manager", "sddm", "gdm", "polkit", "NetworkManager"].contains(&name.as_str()) || name.starts_with("user@") || name.starts_with("plasma-");
        let risk = match op {
            "stop" | "restart" if core => Some("Your desktop or connection depends on this service. You may be logged out and lose unsaved work."),
            "stop" if !user => Some("Programs that depend on this system service may stop working until it is started again."),
            _ => None,
        };
        let op = op.to_string();
        let run = move |s: &mut super::State| {
            let p = s.ui.global::<Pages>();
            p.set_busy(true);
            p.set_error("".into());
            let (name, op) = (name.clone(), op.clone());
            bg(
                move || services::act(&name, user, &op),
                |s, r| {
                    let p = s.ui.global::<Pages>();
                    p.set_busy(false);
                    if let Err(e) = r {
                        p.set_error(e.as_str().into());
                    }
                    s.load_services();
                },
            );
            Ok(())
        };
        match risk {
            Some(body) => self.dialog("confirm", &title, body, if stop { "Stop" } else { "Restart" }, true, run),
            None => drop(run(self)),
        }
    }

    /// Row menu of the services and startup tables, with the same actions as the page's buttons.
    pub fn page_menu(&mut self, t: &str) {
        let p = self.ui.global::<Pages>();
        let m = |id: &str, title: &str, on: bool| MenuLine { id: id.into(), title: title.into(), enabled: on, checked: false };
        let (mut a, mut b) = (vec![], vec![]);
        if t == "startup" && p.get_start_any() {
            a.push(m("toggle", if p.get_start_on() { "Turn off" } else { "Turn on" }, true));
            b.push(m("remove", "Remove", p.get_start_can_remove()));
        } else if t == "services" && !p.get_svc_name().is_empty() {
            let (on, free) = (p.get_svc_active(), !p.get_busy());
            a.extend([m("start", "Start", free && !on), m("stop", "Stop", free && on), m("restart", "Restart", free && on)]);
            if p.get_svc_can_enable() {
                b.push(if p.get_svc_enabled() { m("disable", "Disable", free) } else { m("enable", "Enable", free) });
            }
        }
        let g = self.ui.global::<Tables>();
        g.set_menu1(model(a));
        g.set_menu2(model(b));
        g.set_menu3(model(vec![]));
        g.set_prio(model(vec![]));
    }

    // ---- Startup apps

    pub fn refresh_startup(&mut self) {
        let q = self.query.clone();
        let list = self.page.entries.clone();
        let mut v = vec![];
        for e in list.iter().filter(|e| q.is_empty() || e.name.to_lowercase().contains(&q) || e.exec.to_lowercase().contains(&q)) {
            let i = self.image(&e.icon);
            v.push(self.simple("startup", e.file.clone(), &e.name, i, |c| match c {
                "status" => Val::Text(if e.enabled { "On" } else { "Off" }.into()),
                "scope" => Val::Dim(if e.system { "Everyone" } else { "Only you" }.into()),
                _ => Val::Dim(e.exec.as_str().into()),
            }));
        }
        self.sorted("startup", &mut v);
        self.finish("startup", v);
    }

    pub fn pick_startup(&mut self) {
        self.page.start = self.tables["startup"].cursor.clone();
        let e = self.page.start.as_ref().and_then(|f| self.page.entries.iter().find(|e| e.file == *f));
        let p = self.ui.global::<Pages>();
        p.set_start_any(e.is_some());
        p.set_start_on(e.is_some_and(|e| e.enabled));
        p.set_start_can_remove(e.is_some_and(|e| startup::removable(&e.file)));
        p.set_start_note(match e {
            None => "Select an entry to change it.".into(),
            Some(e) if e.system => format!("{} was installed for everyone. Changes here apply only to you.", e.name).into(),
            Some(e) => format!("{} was added for your account.", e.name).into(),
        });
    }

    fn start_entry(&self) -> Option<startup::Entry> {
        self.page.start.as_ref().and_then(|f| self.page.entries.iter().find(|e| e.file == *f)).cloned()
    }

    pub fn start_toggle(&mut self) {
        let Some(e) = self.start_entry() else { return };
        let r = startup::enable(&e.file, !e.enabled);
        self.startup_done(r);
    }

    pub fn start_remove(&mut self) {
        let Some(e) = self.start_entry() else { return };
        self.dialog("confirm", &format!("Remove {}?", e.name), "It will no longer open when you sign in. The program itself stays installed.", "Remove", true, move |s| {
            let r = startup::remove(&e.file);
            s.startup_done(r);
            Ok(())
        });
    }

    fn startup_done(&mut self, r: Res) {
        self.ui.global::<Pages>().set_error(r.err().unwrap_or_default().as_str().into());
        self.page.entries = startup::list();
        self.pick_startup();
        self.refresh_startup();
    }

    // ---- History and diagnostics

    pub fn show_record(&mut self) {
        let p = self.ui.global::<Pages>();
        p.set_recording(self.cfg.record);
        let size = history::size(&history::dir());
        let days = self.cfg.record_days;
        let keep = if days == 1 { "1 day".to_string() } else { format!("{days} days") };
        p.set_record_note(if self.cfg.record { format!("Recording on this computer only. Kept for {keep}; {} used.", fmt::bytes(size as f64)) } else if size > 0 { format!("Recording is off. Earlier recordings use {}.", fmt::bytes(size as f64)) } else { "Recording is off. Nothing is saved.".into() }.into());
    }

    pub fn record(&mut self, t: f64) {
        if !self.cfg.record || !self.recorder.due(t) {
            return;
        }
        // The busiest by any measure; everything else is noise in a history.
        let mut ix: Vec<usize> = ["top.cpu", "top.mem", "top.gpu"].iter().flat_map(|b| self.ranked(b).into_iter().take(8).map(|x| x.0)).collect();
        ix.sort();
        ix.dedup();
        let apps = ix.iter().map(|&i| { let g = &self.groups[i]; let m = g.members.iter().map(|&i| &self.procs[i]); (g.name.clone(), m.clone().map(|p| p.cpu).sum(), m.clone().map(|p| p.mem).sum(), m.map(|p| p.gpu.unwrap_or(0.0)).sum()) }).collect();
        let days = self.cfg.record_days;
        let r = view::write(|v| self.recorder.write(&v.store, apps, days));
        if let Err(e) = r {
            self.cfg.record = false;
            self.show_record();
            self.toast(&format!("Recording stopped, because it could not be saved: {e}"));
        }
    }

    fn load_history(&mut self) {
        let p = self.ui.global::<Pages>();
        let to = now();
        let from = to - at(&HOURS, p.get_hist_span()) * 3600.0;
        p.set_hist_loading(p.get_hist().row_count() == 0);
        bg(move || history::load(&history::dir(), from, to), move |s, h| s.show_history(h, from, to));
    }

    fn show_history(&mut self, h: history::History, from: f64, to: f64) {
        let p = self.ui.global::<Pages>();
        p.set_hist_loading(false);
        let order = ["cpu.usage", "gpu.usage", "mem.usage", "cpu.temp", "gpu.temp", "net.down", "net.up"];
        let mut ids: Vec<String> = h.series.keys().filter(|k| h.stats(k).is_some_and(|s| s.1 > 0.0)).cloned().collect();
        ids.sort_by_key(|k| (order.iter().position(|o| o == k).unwrap_or(99), k.clone()));
        let v: Vec<HistGraph> = ids
            .iter()
            .filter_map(|k| {
                let (avg, peak) = h.stats(k)?;
                let (name, dev, unit, max) = view::read(|v| v.store.info(k).map(|i| (i.name.clone(), i.device.clone(), i.unit, i.max))).unwrap_or((k.clone(), String::new(), Unit::Count, None));
                let top = if unit == Unit::Percent { max.unwrap_or(100.0) } else { fmt::nice_max(peak, unit) };
                let title = if k.starts_with("disk.") || k.starts_with("fs.") { format!("{name} ({dev})") } else if super::mini::CHOICES.contains(&k.as_str()) { super::mini::short(k).into() } else if k.starts_with("cpu.") { format!("CPU: {name}") } else if k.starts_with("gpu.") { format!("GPU: {name}") } else { name };
                Some(HistGraph { id: format!("{k}|{top}").into(), title: title.into(), color: color(&self.cfg.color(self.color_key(k))), average: fmt::plain(avg, unit).into(), peak: fmt::plain(peak, unit).into(), top: fmt::plain(top, unit).into() })
            })
            .collect();
        let sum = |id: &str| h.series.get(id).map_or(0.0, |v| v.iter().filter(|x| !x.is_nan()).map(|x| *x as f64 * history::STEP).sum());
        p.set_data_use(format!("Data used while recording in this time: {} downloaded, {} uploaded.", fmt::bytes(sum("net.down")), fmt::bytes(sum("net.up"))).into());
        // Same span and same graphs: only redraw them, which keeps the scroll position.
        let old = p.get_hist();
        if old.row_count() == v.len() { v.into_iter().enumerate().for_each(|(i, g)| old.set_row_data(i, g)) } else { p.set_hist(model(v)) }
        let t = |t: f64| if to - from > 86400.0 { fmt::datetime(t)[5..16].to_string() } else { fmt::clock(t)[..5].to_string() };
        p.set_hist_from(t(from).into());
        p.set_hist_to(t(to).into());
        p.set_hist_rev(p.get_hist_rev() + 1);
        self.page.hist_apps = h.apps.clone();
        view::write(|v| {
            v.hist = h;
            v.hist_span = (from, to);
        });
        self.show_record();
        if self.page() == 8 {
            self.refresh_apps();
        }
    }

    pub fn refresh_apps(&mut self) {
        use table::Fmt;
        let mut v = vec![];
        for a in self.page.hist_apps.clone() {
            let ic = self.groups.iter().find(|g| g.name == a.name).map(|g| g.icon.clone()).unwrap_or_default();
            let ic = self.image(&ic);
            v.push(self.simple("apps", a.name.clone(), &a.name, ic, |c| match c {
                "cpu" => Val::Num(a.cpu, Fmt::Pct, 0.0),
                "cpumax" => Val::Num(a.cpu_max as f64, Fmt::Pct, 0.0),
                "mem" => Val::Num(a.mem, Fmt::MB, 0.0),
                "memmax" => Val::Num(a.mem_max, Fmt::MB, 0.0),
                "gpu" => Val::Num(a.gpu, Fmt::Pct, 0.0),
                _ => Val::Num(a.secs, Fmt::Span, 0.0),
            }));
        }
        self.sorted("apps", &mut v);
        self.finish("apps", v);
    }

    fn findings(&mut self) {
        let top = ["top.cpu", "top.mem", "top.gpu"].map(|b| self.ranked(b).first().map(|x| self.groups[x.0].name.clone()).unwrap_or_default());
        let v = view::read(|v| diagnostics::run(&v.store, &self.mem, &top));
        self.ui.global::<Pages>().set_findings(model(v.into_iter().map(|f| FindingRow { level: f.level, title: f.title.into(), evidence: f.evidence.into() }).collect()));
    }

    // ---- Alerts

    pub fn check_alerts(&mut self, t: f64, fresh: bool) {
        self.alerts.resize(self.cfg.rules.len(), Default::default());
        let names: HashSet<String> = if fresh && self.cfg.rules.iter().any(|r| r.enabled && r.target.starts_with("exit:")) { self.procs.iter().map(|p| p.name.to_string()).collect() } else { HashSet::new() };
        let mut fired = vec![];
        for (r, st) in self.cfg.rules.iter().zip(&mut self.alerts) {
            if let Some(n) = r.target.strip_prefix("exit:") {
                if fresh && r.enabled && self.seen.contains(n) && !names.contains(n) && !self.ended.contains(n) && st.closed(r, t) {
                    fired.push((r.clone(), format!("{n} has closed, and it was not ended from Umbrella Monitor.")));
                }
                continue;
            }
            let v = view::read(|v| v.store.latest(&r.target));
            if st.step(r, t, v) {
                fired.push((r.clone(), rule_text(r, v)));
            }
        }
        if fresh {
            self.ended.retain(|n| names.contains(n));
            self.seen = names;
        }
        let any = !fired.is_empty();
        for (r, text) in fired {
            if r.notify {
                alerts::notify(&r.name, &text, r.sound);
            }
            self.cfg.events.push(Event { time: t, name: r.name, text });
        }
        if any {
            let n = self.cfg.events.len().saturating_sub(200);
            self.cfg.events.drain(..n);
            self.save_soon();
            self.show_events();
        }
        let on: Vec<&Rule> = self.cfg.rules.iter().zip(&self.alerts).filter(|x| x.1.active).map(|x| x.0).collect();
        let a = self.ui.global::<Api>();
        let n = on.len() as i32;
        if n > 0 {
            let v = view::read(|v| Some(rule_text(on[0], v.store.latest(&on[0].target)))).unwrap_or_default();
            let more = if n > 1 { format!(" and {} more", n - 1) } else { String::new() };
            a.set_alert_text(format!("{}: {v}{more}", on[0].name).into());
        }
        if a.get_alerts_active() != n {
            a.set_alerts_active(n);
            self.show_rules();
        }
    }

    pub fn show_rules(&mut self) {
        self.alerts.resize(self.cfg.rules.len(), Default::default());
        let v = self.cfg.rules.iter().zip(&self.alerts).map(|(r, s)| AlertRow { name: r.name.as_str().into(), text: rule_text(r, None).into(), on: r.enabled, active: s.active }).collect();
        self.ui.global::<Pages>().set_rules(model(v));
    }

    fn show_events(&mut self) {
        let v = self.cfg.events.iter().rev().map(|e| EventRow { time: fmt::datetime(e.time).into(), name: e.name.as_str().into(), text: e.text.as_str().into() }).collect();
        self.ui.global::<Pages>().set_events(model(v));
    }

    fn rule_edit(&mut self, i: i32) {
        let r = self.cfg.rules.get(i as usize).cloned().unwrap_or_default();
        let d = self.ui.global::<Dialog>();
        let (kind, proc, metric) = split_target(&r.target);
        d.set_input(r.name.as_str().into());
        d.set_r_type(kind);
        d.set_r_proc(proc.into());
        self.page.rule_metric = if kind == 0 { r.target.clone() } else { "cpu.usage".into() };
        d.set_r_metric(if kind == 1 { metric.into() } else { self.metric_name() });
        let unit = self.rule_unit(kind, metric);
        d.set_r_unit(fmt::entry_unit(unit).into());
        d.set_r_above(r.above);
        d.set_r_value(fmt::to_entry(r.threshold, unit).into());
        d.set_r_secs(r.seconds.to_string().into());
        d.set_r_cool((r.cooldown / 60).to_string().into());
        d.set_r_notify(r.notify);
        d.set_r_sound(r.sound);
        self.dialog("rule", if i < 0 { "New alert" } else { "Edit alert" }, "", if i < 0 { "Create" } else { "Save" }, false, move |s| {
            let n = s.read_rule(&r)?;
            if i >= 0 && (i as usize) < s.cfg.rules.len() {
                s.cfg.rules[i as usize] = n;
                s.alerts[i as usize] = Default::default();
            } else {
                s.cfg.rules.push(n);
            }
            s.send_watch();
            s.show_rules();
            s.save_soon();
            Ok(())
        });
    }

    fn metric_name(&self) -> SharedString {
        view::read(|v| v.store.info(&self.page.rule_metric).map(|i| i.name.clone())).unwrap_or(self.page.rule_metric.clone()).into()
    }

    fn rule_unit(&self, kind: i32, metric: &str) -> Unit {
        match (kind, metric) {
            (1, "mem") => Unit::Bytes,
            (1, _) => Unit::Percent,
            _ => view::read(|v| v.store.info(&self.page.rule_metric).map(|i| i.unit)).unwrap_or(Unit::Percent),
        }
    }

    pub fn back_to_rule(&mut self) {
        let d = self.ui.global::<Dialog>();
        d.set_input(self.page.rule_name.clone());
        d.set_title("Alert".into());
        d.set_r_metric(self.metric_name());
        d.set_kind("rule".into());
        self.rule_changed();
    }

    fn rule_changed(&mut self) {
        let d = self.ui.global::<Dialog>();
        let k = d.get_r_type();
        if k == 1 && !["cpu", "mem", "gpu"].contains(&d.get_r_metric().as_str()) {
            d.set_r_metric("cpu".into());
        }
        if k == 0 {
            d.set_r_metric(self.metric_name());
        }
        d.set_r_unit(fmt::entry_unit(self.rule_unit(k, &d.get_r_metric())).into());
        d.set_error("".into());
    }

    fn read_rule(&self, old: &Rule) -> Result<Rule, String> {
        let d = self.ui.global::<Dialog>();
        let k = d.get_r_type();
        let p = d.get_r_proc().trim().to_string();
        if k > 0 && p.is_empty() {
            return Err("Enter the program's name.".into());
        }
        let m = d.get_r_metric();
        let whole = |v: SharedString, what: &str| v.trim().parse::<u32>().ok().filter(|n| *n <= 100_000).ok_or(format!("{what} must be a whole number."));
        let threshold = if k == 2 { 0.0 } else { fmt::from_entry(&d.get_r_value(), self.rule_unit(k, &m)).ok_or("Enter a number as the limit.")? };
        let mut r = Rule {
            name: d.get_input().trim().chars().take(60).collect(),
            enabled: true,
            target: match k {
                0 => self.page.rule_metric.clone(),
                1 => format!("proc.{p}.{m}"),
                _ => format!("exit:{p}"),
            },
            above: d.get_r_above(),
            threshold,
            seconds: if k == 2 { old.seconds } else { whole(d.get_r_secs(), "The duration")? },
            cooldown: whole(d.get_r_cool(), "The rest time")? * 60,
            notify: d.get_r_notify(),
            sound: d.get_r_sound(),
        };
        if r.name.is_empty() {
            r.name = match k {
                0 => format!("{} is too {}", self.metric_name(), if r.above { "high" } else { "low" }),
                1 => format!("{p} uses too {}", if r.above { "much" } else { "little" }),
                _ => format!("{p} closed"),
            };
        }
        Ok(r)
    }

    // ---- Settings

    fn apply_units(&self) {
        use std::sync::atomic::Ordering::Relaxed;
        fmt::FAHRENHEIT.store(self.cfg.fahrenheit, Relaxed);
        fmt::NET_BYTES.store(self.cfg.net_bytes, Relaxed);
    }

    pub fn show_prefs(&mut self) {
        let c = &self.cfg;
        let p = self.ui.global::<Prefs>();
        p.set_theme(THEMES.iter().position(|t| *t == c.theme).unwrap_or(0) as i32);
        p.set_scale((c.scale * 100.0).round());
        p.set_font(c.font);
        p.set_compact(c.compact);
        p.set_radius(c.radius);
        p.set_motion(c.animations);
        p.set_interval(index(&INTERVALS, c.interval));
        p.set_slow(index(&SLOW, c.slow));
        p.set_keep(index(&KEEP, c.keep_minutes));
        p.set_temp(c.fahrenheit as i32);
        p.set_netunit(c.net_bytes as i32);
        p.set_background(BACK.iter().position(|t| *t == c.background).unwrap_or(1) as i32);
        p.set_ping(c.ping.as_str().into());
        p.set_autostart(startup::self_enabled());
        p.set_start_min(c.start_minimized);
        p.set_min_tray(c.minimize_to_tray);
        p.set_close_tray(c.close_to_tray);
        p.set_restore(c.restore_window);
        p.set_remember(c.remember_layout);
        p.set_confirm(c.confirm_end);
        p.set_days(index(&DAYS, c.record_days));
        let names = ["CPU", "GPU", "Memory", "Storage", "Network", "Temperature", "Power"];
        p.set_colors(model(config::COLORS.iter().zip(names).map(|(k, n)| Series { src: k.0.into(), name: n.into(), color: color(&c.color(k.0)) }).collect()));
        self.show_sensors();
    }

    pub fn show_sensors(&self) {
        let v = view::read(|v| v.store.infos().iter().filter(|i| i.id.starts_with("sensor.")).map(|i| Pick { id: i.id.as_str().into(), name: format!("{}, {}", i.device, i.name).into(), on: !self.cfg.hidden_sensors.contains(&i.id) }).collect::<Vec<_>>());
        self.ui.global::<Prefs>().set_sensors(model(v));
    }

    fn prefs_changed(&mut self) {
        let old = self.cfg.clone();
        let p = self.ui.global::<Prefs>();
        let c = &mut self.cfg;
        c.theme = at(&THEMES, p.get_theme()).into();
        c.scale = p.get_scale() / 100.0;
        c.font = p.get_font();
        c.compact = p.get_compact();
        c.radius = p.get_radius();
        c.animations = p.get_motion();
        c.interval = at(&INTERVALS, p.get_interval());
        c.slow = at(&SLOW, p.get_slow());
        c.keep_minutes = at(&KEEP, p.get_keep());
        c.fahrenheit = p.get_temp() == 1;
        c.net_bytes = p.get_netunit() == 1;
        c.background = at(&BACK, p.get_background()).into();
        c.start_minimized = p.get_start_min();
        c.minimize_to_tray = p.get_min_tray();
        c.close_to_tray = p.get_close_tray();
        c.restore_window = p.get_restore();
        c.remember_layout = p.get_remember();
        c.confirm_end = p.get_confirm();
        c.record_days = at(&DAYS, p.get_days());
        let host = p.get_ping().trim().to_string();
        let good = host.len() <= 253 && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c)) && !host.starts_with('-');
        if good {
            c.ping = host;
        }
        let auto = p.get_autostart();
        if !good {
            self.toast("Enter a host name or an IP address.");
        }
        if auto != startup::self_enabled() {
            if let Err(e) = startup::set_self(auto, false) {
                self.toast(&e);
            }
        }
        if self.cfg != old {
            self.apply_config();
        }
    }

    /// Put every setting into effect.
    pub fn apply_config(&mut self) {
        let c = &self.cfg;
        let _ = self.cmd.send(Cmd::Interval(c.interval));
        let _ = self.cmd.send(Cmd::SlowInterval(c.slow));
        let _ = self.cmd.send(Cmd::Ping(c.ping.clone()));
        view::write(|v| v.store.keep = c.keep_minutes as f64 * 60.0);
        self.apply_units();
        self.apply_background();
        self.apply_theme();
        self.show_tiles();
        self.show_minis();
        self.show_record();
        if self.page() == 2 {
            self.show_perf();
        }
        let (ui, k) = (self.ui.as_weak(), self.cfg.scale);
        slint::Timer::single_shot(Duration::ZERO, move || if let Some(u) = ui.upgrade() { super::rescale(u.window(), k) });
        self.save_soon();
    }

    fn replace_config(&mut self, c: Config) {
        self.cfg = c.sane();
        for t in TABLES {
            self.tables.insert(t, table::Table { lines: self.tables[t].lines.clone(), ..table::Table::new(t, &self.cfg) });
            self.show_columns(t);
        }
        self.alerts.clear();
        self.apply_config();
        self.send_watch();
        self.show_prefs();
        self.show_rules();
        self.show_events();
        let l = self.cfg.layout.clone();
        self.use_layout(&l);
    }

    fn prefs_do(&mut self, what: &str) {
        if let Some(n) = what.strip_prefix("export-layout:") {
            let l = self.cfg.get_layout(n);
            return self.export_layout(&l);
        }
        if let Some(n) = what.strip_prefix("reset-layout:") {
            return self.reset_layout(n);
        }
        if let Some(n) = what.strip_prefix("delete-layout:") {
            return self.delete_layout(n);
        }
        match what {
            "folder" => {
                let p = config::path().to_string_lossy().into_owned();
                self.save();
                bg(move || crate::os::actions::reveal(&p), |s, r| if let Err(e) = r { s.toast(&e) });
            }
            "export" => {
                // Past alerts name programs and times, which nobody means to share.
                let c = Config { events: vec![], ..self.cfg.clone() };
                match serde_json::to_vec_pretty(&c) {
                    Ok(d) => self.save_file("Export settings", "umbrella-monitor-settings.json", "json", d),
                    Err(e) => self.toast(&e.to_string()),
                }
            }
            "import" => self.open_file("Import settings", "json", |s, t| {
                let bad = "This file does not contain Umbrella Monitor settings.";
                let raw: serde_json::Value = serde_json::from_str(&t).map_err(|_| bad.to_string())?;
                if raw.get("layout").is_none() || raw.get("interval").is_none() {
                    return Err(bad.into());
                }
                let c: Config = serde_json::from_value(raw).map_err(|_| bad.to_string())?;
                s.replace_config(c);
                s.toast("Settings imported.");
                Ok(())
            }),
            "reset" => self.dialog("confirm", "Reset all settings?", "Preferences, alerts and your own layouts are deleted. Recorded history is kept.", "Reset", true, |s| {
                s.replace_config(Config::default());
                Ok(())
            }),
            _ => {}
        }
    }

    // ---- Files

    pub fn save_file(&mut self, title: &str, name: &str, ext: &'static str, data: Vec<u8>) {
        let (title, name) = (title.to_string(), name.to_string());
        bg(
            move || match portal::pick(&title, Some(&name), ext)? {
                Some(p) => crate::os::write_atomic(&p, &data).map(|_| Some(p)).map_err(|e| format!("The file could not be saved: {e}")),
                None => Ok(None),
            },
            |s, r| match r {
                Ok(Some(p)) => s.toast(&format!("Saved as {}.", p.file_name().unwrap_or_default().to_string_lossy())),
                Ok(None) => {}
                Err(e) => s.toast(&e),
            },
        );
    }

    pub fn open_file(&mut self, title: &str, ext: &'static str, f: impl FnOnce(&mut super::State, String) -> Res + Send + 'static) {
        let title = title.to_string();
        bg(
            move || -> Result<Option<String>, String> {
                let Some(p) = portal::pick(&title, None, ext)? else { return Ok(None) };
                if std::fs::metadata(&p).is_ok_and(|m| m.len() > 8 << 20) {
                    return Err("This file is too large.".into());
                }
                std::fs::read_to_string(p).map(Some).map_err(|e| format!("The file could not be read: {e}"))
            },
            |s, r| {
                if let Err(e) = match r {
                    Ok(Some(t)) => f(s, t),
                    Ok(None) => Ok(()),
                    Err(e) => Err(e),
                } {
                    s.toast(&e);
                }
            },
        );
    }
}

fn state_text(s: &str) -> &str {
    match s {
        "active" => "Running",
        "inactive" => "Stopped",
        "failed" => "Failed",
        "activating" => "Starting",
        "deactivating" => "Stopping",
        "reloading" => "Reloading",
        o => o,
    }
}

fn enabled_text(s: &str) -> &str {
    match s {
        "enabled" | "enabled-runtime" => "Enabled",
        "disabled" => "Disabled",
        // Started by other services when they need it.
        "static" | "indirect" | "generated" | "alias" | "linked" | "transient" => "On demand",
        "masked" | "masked-runtime" => "Blocked",
        "" => "",
        o => o,
    }
}

/// (kind, program, resource)
fn split_target(t: &str) -> (i32, String, &str) {
    if let Some(p) = t.strip_prefix("exit:") {
        return (2, p.into(), "");
    }
    if let Some((p, m)) = t.strip_prefix("proc.").and_then(|t| t.rsplit_once('.')) {
        return (1, p.into(), m);
    }
    (0, String::new(), t)
}

fn rule_text(r: &Rule, v: Option<f32>) -> String {
    let (kind, p, m) = split_target(&r.target);
    if kind == 2 {
        return format!("When {p} closes without being ended here.");
    }
    let (name, unit) = match (kind, m) {
        (1, "mem") => (format!("{p} memory"), Unit::Bytes),
        (1, m) => (format!("{p} {}", m.to_uppercase()), Unit::Percent),
        _ => view::read(|v| v.store.info(&r.target).map(|i| (i.name.clone(), i.unit))).unwrap_or((r.target.clone(), Unit::Count)),
    };
    let lim = fmt::plain(r.threshold, unit);
    let side = if r.above { "above" } else { "below" };
    match v {
        Some(v) => format!("{name} is at {}, {side} the limit of {lim}.", fmt::plain(v, unit)),
        None => format!("{name} {side} {lim} for {}.", fmt::span(r.seconds)),
    }
}

pub fn callbacks(ui: &App) {
    let p = Pages::get(ui);
    p.on_pick_card(|i| {
        with(move |s| {
            if let Some(c) = s.page.cards.get(i as usize).cloned() {
                s.page.card = c;
                s.show_perf();
            }
        })
    });
    p.on_pick_span(|i| {
        with(move |s| {
            s.page.span = i.clamp(0, 5) as usize;
            s.show_perf();
        })
    });
    p.on_toggle_section(|i| {
        with(move |s| {
            let Some(t) = s.page.hw.get(i as usize).map(|x| x.title.clone()) else { return };
            if !s.page.hw_open.remove(&t) {
                s.page.hw_open.insert(t.clone());
            }
            let m = s.ui.global::<Pages>().get_hardware();
            if let Some(mut r) = m.row_data(i as usize) {
                r.open = s.page.hw_open.contains(&t);
                m.set_row_data(i as usize, r);
            }
        })
    });
    p.on_hardware_copy(|| with(|s| { let t = s.hardware_text(); s.copy(&t) }));
    p.on_hardware_export(|| with(|s| { let t = s.hardware_text(); s.save_file("Export hardware list", "hardware.txt", "txt", t.into_bytes()) }));
    p.on_hardware_refresh(|| with(|s| s.load_hardware()));
    p.on_pick_svc_filter(|i| {
        with(move |s| {
            s.page.svc_filter = i;
            s.refresh_services();
        })
    });
    p.on_svc(|op| with(move |s| s.service_do(&op)));
    p.on_refresh(|| with(|s| { s.ui.global::<Pages>().set_error("".into()); s.load_services() }));
    p.on_start_toggle(|| with(|s| s.start_toggle()));
    p.on_start_remove(|| with(|s| s.start_remove()));
    p.on_start_add(|n, c| {
        let r = startup::add(&n, &c);
        let e = r.clone().err().unwrap_or_default();
        if r.is_ok() {
            with(|s| s.startup_done(Ok(())));
        }
        e.into()
    });
    p.on_set_recording(|on| {
        with(move |s| {
            s.cfg.record = on;
            s.show_record();
            s.save_soon();
        })
    });
    p.on_pick_hist_span(|i| {
        with(move |s| {
            let p = s.ui.global::<Pages>();
            p.set_hist_span(i);
            p.set_hist(model(vec![]));
            s.load_history();
        })
    });
    p.on_export(|k| {
        with(move |s| {
            let name = format!("umbrella-monitor-{}.{k}", fmt::date(now()));
            let (d, ext) = view::read(|v| if k == "csv" { (v.hist.csv(), "csv") } else { (v.hist.json(), "json") });
            s.save_file("Export history", &name, ext, d.into_bytes());
        })
    });
    p.on_clear_history(|| {
        with(|s| {
            s.dialog("confirm", "Delete all recordings?", "Recorded performance history is removed from this computer. This cannot be undone.", "Delete", true, |s| {
                history::clear(&history::dir());
                s.ui.global::<Pages>().set_hist(model(vec![]));
                s.load_history();
                Ok(())
            })
        })
    });
    p.on_refresh_findings(|| with(|s| { s.findings(); s.refresh_apps() }));
    p.on_hist_line(|id, w, h, fill, _| {
        let Some((id, top)) = id.split_once('|') else { return "".into() };
        view::read(|v| crate::store::path(&v.hist.points(id, v.hist_span.0, v.hist_span.1, w), h, 0.0, top.parse().unwrap_or(1.0), fill)).into()
    });
    p.on_rule_toggle(|i, on| {
        with(move |s| {
            if let Some(r) = s.cfg.rules.get_mut(i as usize) {
                r.enabled = on;
                s.alerts[i as usize] = Default::default();
                s.send_watch();
                s.show_rules();
                s.save_soon();
            }
        })
    });
    p.on_rule_edit(|i| with(move |s| s.rule_edit(i)));
    p.on_rule_remove(|i| {
        with(move |s| {
            let i = i as usize;
            if i >= s.cfg.rules.len() {
                return;
            }
            let r = s.cfg.rules.remove(i);
            s.alerts.remove(i);
            s.send_watch();
            s.show_rules();
            s.save_soon();
            s.toast_with(&format!("{} was deleted.", r.name.clone()), "Undo", move |s| {
                s.cfg.rules.insert(i.min(s.cfg.rules.len()), r.clone());
                s.alerts.clear();
                s.send_watch();
                s.show_rules();
                s.save_soon();
            });
        })
    });
    p.on_clear_events(|| {
        with(|s| {
            s.cfg.events.clear();
            s.show_events();
            s.save_soon();
        })
    });
    let d = Dialog::get(ui);
    d.on_r_pick(|| with(|s| s.pick_rule_metric()));
    d.on_r_changed(|| with(|s| s.rule_changed()));

    let f = Prefs::get(ui);
    f.on_changed(|| with(|s| s.prefs_changed()));
    f.on_accent(|c| {
        with(move |s| {
            s.cfg.accent = c.into();
            s.apply_theme();
            s.save_soon();
        })
    });
    f.on_color(|k, c| {
        with(move |s| {
            s.cfg.colors.insert(k.into(), c.into());
            s.show_prefs();
            s.show_tiles();
            s.show_minis();
            s.save_soon();
        })
    });
    f.on_sensor(|id, on| {
        with(move |s| {
            s.cfg.hidden_sensors.retain(|x| id != x.as_str());
            if !on {
                s.cfg.hidden_sensors.push(id.into());
            }
            s.save_soon();
        })
    });
    f.on_do(|w| with(move |s| s.prefs_do(&w)));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn targets() {
        assert_eq!(split_target("proc.my.app.cpu"), (1, "my.app".into(), "cpu"));
        assert_eq!(split_target("exit:firefox"), (2, "firefox".into(), ""));
        assert_eq!(split_target("cpu.temp"), (0, String::new(), "cpu.temp"));
    }
}
