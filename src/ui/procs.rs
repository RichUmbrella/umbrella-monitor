//! Process lists (Processes, Details, Users) and everything you can do to a process.
use super::table::{Fmt, Line, Val};
use super::*;
use crate::os::actions::{self, Guard};
use crate::sys::procs::Proc;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// One process, or the sum of several.
#[derive(Clone)]
struct Agg {
    n: usize,
    cpu: f64,
    mem: f64,
    read: Option<f64>,
    write: Option<f64>,
    down: Option<f64>,
    up: Option<f64>,
    gpu: Option<f64>,
    vram: Option<f64>,
    threads: u32,
    main: usize,
}

fn sum(ps: &[Proc], ix: &[usize]) -> Agg {
    fn opt(ps: &[Proc], ix: &[usize], f: impl Fn(&Proc) -> Option<f64>) -> Option<f64> {
        ix.iter().filter_map(|&i| f(&ps[i])).fold(None, |a, v| Some(a.unwrap_or(0.0) + v))
    }
    Agg {
        n: ix.len(),
        cpu: ix.iter().map(|&i| ps[i].cpu as f64).sum(),
        mem: ix.iter().map(|&i| ps[i].mem).sum(),
        read: opt(ps, ix, |p| p.read),
        write: opt(ps, ix, |p| p.write),
        down: opt(ps, ix, |p| p.down),
        up: opt(ps, ix, |p| p.up),
        gpu: opt(ps, ix, |p| p.gpu.map(f64::from)).map(|g| g.min(100.0)),
        vram: opt(ps, ix, |p| p.vram),
        threads: ix.iter().map(|&i| ps[i].threads).sum(),
        main: ix[0],
    }
}

pub fn priority(nice: i32) -> &'static str {
    match nice {
        i32::MIN..=-11 => "Very high",
        -10..=-1 => "High",
        0 => "Normal",
        1..=10 => "Low",
        _ => "Very low",
    }
}

fn status(p: &Proc) -> &'static str {
    match p.state {
        'T' | 't' => "Suspended",
        'Z' => "Ended",
        _ => "",
    }
}

fn heat(v: f64, full: f64) -> f32 {
    // Every cell keeps a faint tint, so the measured columns read as one block.
    (0.06 + (v / full).clamp(0.0, 1.0).powf(0.65) * 0.94) as f32
}

impl State {
    fn val(&self, a: &Agg, col: &str) -> Val {
        let p = &self.procs[a.main];
        let num = |v: Option<f64>, f, full| v.map_or(Val::None, |v| Val::Num(v, f, if full > 0.0 { heat(v, full) } else { 0.0 }));
        let add = |a: Option<f64>, b: Option<f64>| a.zip(b).map(|(a, b)| a + b);
        match col {
            "cpu" => num(Some(a.cpu), Fmt::Pct, 14.0),
            "mem" => num(Some(a.mem), Fmt::MB, self.ram * 0.25),
            "disk" => num(add(a.read, a.write), Fmt::MBs, 400e6),
            "read" => num(a.read, Fmt::MBs, 0.0),
            "write" => num(a.write, Fmt::MBs, 0.0),
            "net" => num(add(a.down, a.up), Fmt::Net, 40e6),
            "down" => num(a.down, Fmt::Net, 0.0),
            "up" => num(a.up, Fmt::Net, 0.0),
            "gpu" => num(a.gpu, Fmt::Pct, 60.0),
            "vram" => num(a.vram, Fmt::MB, 0.0),
            "threads" => num(Some(a.threads as f64), Fmt::Int, 0.0),
            "pid" => num(Some(p.pid as f64), Fmt::Int, 0.0),
            "ppid" => num(Some(p.ppid as f64), Fmt::Int, 0.0),
            "time" => num(Some((self.uptime - p.start as f64 / self.hz).max(0.0)), Fmt::Span, 0.0),
            "user" => Val::Text(self.user(p.uid)),
            "prio" => Val::Text(priority(p.nice).into()),
            "path" => Val::Dim(if p.exe.is_empty() { "".into() } else { p.exe.clone() }),
            "cmd" => Val::Dim(p.cmd.clone()),
            "status" => Val::Text(if a.n == 1 { status(p) } else { "" }.into()),
            _ => Val::Text("".into()),
        }
    }

    pub fn user(&self, uid: u32) -> Arc<str> {
        self.users.borrow_mut().entry(uid).or_insert_with(|| crate::os::users::name(uid).into()).clone()
    }

    fn matches(&self, p: &Proc) -> bool {
        let q = &self.query;
        q.is_empty() || p.name.to_lowercase().contains(q) || p.pid.to_string() == *q || p.cmd.to_lowercase().contains(q) || *self.user(p.uid) == **q
    }

    fn line(&self, t: &str, key: String, name: String, icon: Image, a: &Agg, depth: i32, group: bool) -> Line {
        let tb = &self.tables[t];
        Line {
            selected: tb.selected.contains(&key),
            open: tb.open.contains(&key),
            vals: tb.shown().map(|c| self.val(a, &c.id)).collect(),
            key,
            name: name.into(),
            icon,
            depth,
            group,
            pinned: false,
            state: Default::default(),
        }
    }

    /// Order a list of (name, sum) by the table's sort column.
    fn order(&self, t: &str, v: &mut [(String, Agg, bool, usize)]) {
        let (col, desc) = self.tables[t].sort.clone();
        let mut keyed: Vec<(Val, (String, Agg, bool, usize))> = v.iter().map(|x| (if col == "name" { Val::Text(x.0.as_str().into()) } else { self.val(&x.1, &col) }, x.clone())).collect();
        keyed.sort_by(|a, b| {
            let o = a.0.cmp(&b.0);
            let o = if desc { o.reverse() } else { o };
            // Pinned first; equal values keep a steady order so rows do not jump around.
            b.1 .2.cmp(&a.1 .2).then(o).then_with(|| a.1 .0.cmp(&b.1 .0)).then(self.procs[a.1 .1.main].pid.cmp(&self.procs[b.1 .1.main].pid))
        });
        v.iter_mut().zip(keyed).for_each(|(a, b)| *a = b.1);
    }

    fn key_of(&self, i: usize) -> String {
        format!("p:{}:{}", self.procs[i].pid, self.procs[i].start)
    }

    fn proc_icon(&mut self, i: usize) -> Image {
        let name = self.apps.of(&self.procs[i]).map(|a| a.icon.clone()).unwrap_or_default();
        self.image(&name)
    }

    fn plain_list(&mut self, t: &'static str, ix: Vec<usize>, depth: i32, out: &mut Vec<Line>) {
        let mut v: Vec<_> = ix.into_iter().map(|i| (self.procs[i].name.to_string(), sum(&self.procs, &[i]), self.cfg.pinned.contains(&self.procs[i].name.to_string()) && depth == 0, i)).collect();
        self.order(t, &mut v);
        for (name, a, pin, i) in v {
            let icon = self.proc_icon(i);
            let mut l = self.line(t, self.key_of(i), name, icon, &a, depth, false);
            l.pinned = pin;
            out.push(l);
        }
    }

    pub fn refresh_procs(&mut self) {
        let kernel = self.cfg.show_kernel;
        let vis: Vec<usize> = (0..self.procs.len()).filter(|&i| (kernel || !self.procs[i].kernel) && self.matches(&self.procs[i])).collect();
        let mut out = vec![];
        match self.cfg.view.as_str() {
            "flat" => self.plain_list("procs", vis, 0, &mut out),
            "tree" => self.tree(vis, &mut out),
            _ => self.group_list(&mut out),
        }
        self.finish("procs", out);
    }

    fn group_list(&mut self, out: &mut Vec<Line>) {
        let t = "procs";
        let gs = std::mem::take(&mut self.groups);
        let mut v = vec![];
        for (gi, g) in gs.iter().enumerate() {
            if g.key == "kernel" && !self.cfg.show_kernel {
                continue;
            }
            // A match on the application keeps all of it, otherwise only matching processes.
            let whole = self.query.is_empty() || g.name.to_lowercase().contains(&self.query);
            let m: Vec<usize> = if whole { g.members.clone() } else { g.members.iter().copied().filter(|&i| self.matches(&self.procs[i])).collect() };
            if m.is_empty() {
                continue;
            }
            v.push((g.name.clone(), sum(&self.procs, &m), self.cfg.pinned.contains(&g.name), gi, m));
        }
        let mut order: Vec<_> = v.iter().enumerate().map(|(i, x)| (x.0.clone(), x.1.clone(), x.2, i)).collect();
        self.order(t, &mut order);
        for (name, a, pin, i) in order {
            let (gi, m) = (v[i].3, &v[i].4);
            let icon = self.image(&gs[gi].icon);
            let key = format!("g:{}", gs[gi].key);
            let title = if m.len() > 1 { format!("{name} ({})", m.len()) } else { name };
            let mut l = self.line(t, key, title, icon, &a, 0, m.len() > 1);
            l.pinned = pin;
            if m.iter().any(|&i| status(&self.procs[i]) == "Suspended") && m.len() > 1 {
                l.state = "Suspended".into();
            }
            let open = l.open && l.group;
            out.push(l);
            if open {
                self.plain_list(t, m.clone(), 1, out);
            }
        }
        self.groups = gs;
    }

    fn tree(&mut self, vis: Vec<usize>, out: &mut Vec<Line>) {
        let set: HashSet<usize> = vis.iter().copied().collect();
        let by: HashMap<i32, usize> = vis.iter().map(|&i| (self.procs[i].pid, i)).collect();
        let mut kids: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut roots = vec![];
        for &i in &set {
            match by.get(&self.procs[i].ppid).filter(|&&p| p != i) {
                Some(&p) => kids.entry(p).or_default().push(i),
                None => roots.push(i),
            }
        }
        fn walk(s: &mut State, ix: Vec<usize>, depth: i32, kids: &HashMap<usize, Vec<usize>>, out: &mut Vec<Line>) {
            let mut v: Vec<_> = ix.into_iter().map(|i| (s.procs[i].name.to_string(), sum(&s.procs, &[i]), false, i)).collect();
            s.order("procs", &mut v);
            for (name, a, _, i) in v {
                let icon = s.proc_icon(i);
                let k = kids.get(&i);
                let mut l = s.line("procs", s.key_of(i), name, icon, &a, depth.min(12), k.is_some());
                // Closed branches are remembered, so a tree starts out fully open.
                l.open = !l.open;
                let open = l.open;
                out.push(l);
                if let Some(k) = k.filter(|_| open && depth < 200) {
                    walk(s, k.clone(), depth + 1, kids, out);
                }
            }
        }
        walk(self, roots, 0, &kids, out);
    }

    pub fn refresh_details(&mut self) {
        let vis = (0..self.procs.len()).filter(|&i| (self.cfg.show_kernel || !self.procs[i].kernel) && self.matches(&self.procs[i])).collect();
        let mut out = vec![];
        self.plain_list("details", vis, 0, &mut out);
        self.finish("details", out);
    }

    pub fn refresh_users(&mut self) {
        let mut by: HashMap<u32, Vec<usize>> = HashMap::new();
        for (i, p) in self.procs.iter().enumerate().filter(|(_, p)| !p.kernel) {
            by.entry(p.uid).or_default().push(i);
        }
        let mut v: Vec<_> = by.iter().map(|(u, ix)| (self.user(*u).to_string(), sum(&self.procs, ix), self.sessions.iter().any(|s| s.uid == *u), *u as usize)).collect();
        if !self.query.is_empty() {
            v.retain(|x| x.0.contains(&self.query) || by[&(x.3 as u32)].iter().any(|&i| self.matches(&self.procs[i])));
        }
        self.order("users", &mut v);
        let mut out = vec![];
        for (name, a, signed, uid) in v {
            let s: Vec<_> = self.sessions.iter().filter(|s| s.uid == uid as u32).cloned().collect();
            let text = s
                .iter()
                .map(|s| {
                    let from = if s.remote.is_empty() { s.seat.clone() } else { format!("from {}", s.remote) };
                    format!("{} {from}, since {}", s.kind, &fmt::datetime(s.since)[..16])
                })
                .collect::<Vec<_>>()
                .join("; ");
            let icon = self.image("user-identity");
            let mut l = self.line("users", format!("u:{uid}"), format!("{name} ({})", a.n), icon, &a, 0, true);
            for (c, v) in self.tables["users"].shown().zip(&mut l.vals) {
                match c.id.as_str() {
                    "status" => *v = Val::Text(if s.iter().any(|s| s.state == "active") { "Active" } else if signed { "Signed in" } else { "Background" }.into()),
                    "session" => *v = Val::Dim(text.as_str().into()),
                    _ => {}
                }
            }
            let open = l.open;
            out.push(l);
            if open {
                let ix = by[&(uid as u32)].clone();
                self.plain_list("users", ix, 1, &mut out);
            }
        }
        self.finish("users", out);
    }

    /// Processes the current selection of a table stands for.
    pub fn targets(&self, t: &str) -> Vec<(i32, u64)> {
        let mut v = vec![];
        for k in &self.tables[t].selected {
            if let Some((p, s)) = k.strip_prefix("p:").and_then(|r| r.split_once(':')) {
                v.extend(p.parse().ok().zip(s.parse().ok()));
            } else if let Some(g) = k.strip_prefix("g:").and_then(|g| self.groups.iter().find(|x| x.key == g)) {
                v.extend(g.members.iter().map(|&i| (self.procs[i].pid, self.procs[i].start)));
            }
        }
        v.sort();
        v.dedup();
        v
    }

    fn find(&self, id: (i32, u64)) -> Option<&Proc> {
        self.procs.iter().find(|p| (p.pid, p.start) == id)
    }

    fn with_children(&self, ids: &[(i32, u64)]) -> Vec<(i32, u64)> {
        let mut out = ids.to_vec();
        let mut i = 0;
        while i < out.len() {
            let pid = out[i].0;
            for p in self.procs.iter().filter(|p| p.ppid == pid) {
                if !out.contains(&(p.pid, p.start)) {
                    out.push((p.pid, p.start));
                }
            }
            i += 1;
        }
        out
    }

    /// What the selection is called in questions and messages.
    fn label(&self, t: &str, ids: &[(i32, u64)]) -> String {
        let tb = &self.tables[t];
        if let [k] = &tb.selected.iter().collect::<Vec<_>>()[..] {
            if let Some(g) = k.strip_prefix("g:").and_then(|g| self.groups.iter().find(|x| x.key == g)) {
                return g.name.clone();
            }
        }
        match ids {
            [one] => self.find(*one).map(|p| p.name.to_string()).unwrap_or_else(|| "the process".into()),
            _ => format!("{} processes", ids.len()),
        }
    }

    pub fn proc_menu(&mut self, t: &str) {
        let ids = self.targets(t);
        let m = |id: &str, title: &str, on: bool| MenuLine { id: id.into(), title: title.into(), enabled: on, checked: false };
        let one = self.tables[t].selected.len() == 1 && !ids.is_empty();
        let first = ids.first().and_then(|i| self.find(*i)).cloned();
        let any = !ids.is_empty();
        let stopped = first.as_ref().is_some_and(|p| status(p) == "Suspended");
        let label = self.label(t, &ids);
        let pinned = self.cfg.pinned.contains(&label);
        let watched = first.as_ref().is_some_and(|p| self.cfg.watched.contains(&p.name.to_string()));
        let has_path = first.as_ref().is_some_and(|p| !p.exe.is_empty());
        let nice = first.as_ref().map_or(0, |p| p.nice);
        let prio = [("-10", "Very high"), ("-5", "High"), ("0", "Normal"), ("10", "Low"), ("19", "Very low")];
        let prio: Vec<MenuLine> = if any { prio.iter().map(|(v, n)| MenuLine { id: format!("nice:{v}").into(), title: (*n).into(), enabled: true, checked: priority(nice) == *n || (*v == "-10" && nice == -10) }).collect() } else { vec![] };
        let g = self.ui.global::<Tables>();
        g.set_menu1(model(vec![m("end", "End task", any), m("kill", "Force stop", any), m("tree", "End process tree", any), m("stop", "Suspend", any && !stopped), m("cont", "Resume", any && stopped)]));
        g.set_prio(model(prio));
        g.set_menu2(model(vec![m("affinity", "Set processor affinity…", one), m("reveal", "Open file location", one && has_path), m("pid", "Copy PID", any), m("path", "Copy program path", has_path), m("cmd", "Copy command line", one)]));
        g.set_menu3(model(vec![m("pin", if pinned { "Unpin" } else { "Pin to top" }, one), m("watch", if watched { "Stop monitoring" } else { "Monitor on dashboard" }, one), m("props", "Properties", one)]));
    }

    pub fn proc_act(&mut self, t: &'static str, id: &str) {
        if id == "run" {
            return self.dialog("run", "Run new task", "", "Run", false, |s| {
                let d = s.ui.global::<Dialog>();
                actions::run(&d.get_input(), d.get_flag())
            });
        }
        let ids = self.targets(t);
        let Some(first) = ids.first().and_then(|i| self.find(*i)).cloned() else {
            return self.toast("Select a process first.");
        };
        let label = self.label(t, &ids);
        match id {
            "end" => self.stop(ids, label, libc::SIGTERM),
            "kill" => self.stop(ids, label, libc::SIGKILL),
            "tree" => {
                let all = self.with_children(&ids);
                let label = format!("{label} and everything it started");
                self.stop(all, label, libc::SIGTERM)
            }
            "stop" | "cont" => {
                let sig = if id == "stop" { libc::SIGSTOP } else { libc::SIGCONT };
                if id == "stop" {
                    // Freezing the desktop itself would leave no way to undo it.
                    if let Some(p) = ids.iter().filter_map(|i| self.find(*i)).find(|p| !matches!(actions::guard(p), Guard::None)) {
                        let m = format!("{} cannot be suspended, because your session depends on it.", p.name);
                        return self.toast(&m);
                    }
                }
                self.each(ids, move |(p, s)| actions::signal(p, s, sig), |_| {});
            }
            "affinity" => {
                let Some(cpus) = actions::affinity(first.pid, self.hw.threads) else {
                    return self.toast("The process has already ended.");
                };
                self.ui.global::<Dialog>().set_cpus(model(cpus));
                self.dialog("affinity", "Processor affinity", &format!("Choose the processor threads {label} may use."), "Apply", false, move |s| {
                    let c: Vec<bool> = s.ui.global::<Dialog>().get_cpus().iter().collect();
                    if !c.contains(&true) {
                        return Err("Choose at least one processor thread.".into());
                    }
                    s.each(ids.clone(), move |(p, st)| actions::set_affinity(p, st, &c), |_| {});
                    Ok(())
                });
            }
            "reveal" => {
                let p = first.exe.to_string();
                bg(move || actions::reveal(&p), |s, r| if let Err(e) = r { s.toast(&e) });
            }
            "pid" => self.copy(&ids.iter().map(|i| i.0.to_string()).collect::<Vec<_>>().join(" ")),
            "path" => self.copy(&first.exe),
            "cmd" => self.copy(if first.cmd.is_empty() { &first.name } else { &first.cmd }),
            "pin" => {
                if !self.cfg.pinned.contains(&label) {
                    self.cfg.pinned.push(label);
                } else {
                    self.cfg.pinned.retain(|p| *p != label);
                }
                self.save_soon();
                self.refresh_page();
            }
            "watch" => {
                let name = first.name.to_string();
                if self.cfg.watched.contains(&name) {
                    self.cfg.watched.retain(|w| *w != name);
                    self.toast(&format!("{name} is no longer monitored."));
                } else {
                    self.cfg.watched.push(name.clone());
                    self.add_tile(crate::config::Tile { metrics: vec![format!("proc.{name}.cpu"), format!("proc.{name}.mem")], title: name.clone(), ..Default::default() });
                    self.toast(&format!("A tile for {name} was added to the {} layout.", self.cfg.layout));
                }
                self.send_watch();
                self.save_soon();
            }
            "props" => self.properties(first),
            _ => {
                if let Some(n) = id.strip_prefix("nice:").and_then(|n| n.parse::<i32>().ok()) {
                    self.each(ids, move |(p, s)| actions::set_nice(p, s, n), |_| {});
                }
            }
        }
    }

    fn stop(&mut self, ids: Vec<(i32, u64)>, label: String, sig: i32) {
        let ps: Vec<&Proc> = ids.iter().filter_map(|i| self.find(*i)).collect();
        let mut warn = "";
        for p in &ps {
            match actions::guard(p) {
                Guard::Blocked(why) => {
                    let m = format!("{} cannot be ended. {why}", p.name);
                    return self.toast(&m);
                }
                Guard::Warn(w) => warn = w,
                Guard::None => {}
            }
        }
        let kill = sig == libc::SIGKILL;
        let many = if ps.len() > 1 { format!(" This affects {} processes.", ps.len()) } else { String::new() };
        let name = label.clone();
        let go = move |s: &mut State| {
            let ids = ids.clone();
            let label2 = label.clone();
            s.ended.extend(ids.iter().filter_map(|i| s.find(*i)).map(|p| p.name.to_string()).collect::<Vec<_>>());
            let left = ids.clone();
            s.each(ids, move |(p, st)| actions::signal(p, st, sig), move |s| {
                if !kill {
                    s.check_ended(left.clone(), label2.clone());
                }
            });
            Ok(())
        };
        if warn.is_empty() && !kill && !self.cfg.confirm_end && many.is_empty() {
            let _ = go(self);
            return;
        }
        let (title, text) = if kill {
            (format!("Force stop {}?", name), "It stops at once and cannot save anything. Unsaved work will be lost.")
        } else {
            (format!("End {}?", name), "It is asked to close. Unsaved work may be lost.")
        };
        let body = if warn.is_empty() { format!("{text}{many}") } else { format!("{warn} {text}{many}") };
        self.dialog("confirm", &title, &body, if kill { "Force stop" } else { "End task" }, true, go);
    }

    /// Some programs ignore a polite request. Offer to force them after a few seconds.
    fn check_ended(&mut self, ids: Vec<(i32, u64)>, label: String) {
        slint::Timer::single_shot(std::time::Duration::from_secs(5), move || {
            let left: Vec<_> = ids.iter().copied().filter(|(p, s)| actions::alive(*p, *s) && crate::sys::read(format!("/proc/{p}/stat")).is_some_and(|t| !t.contains(") Z"))).collect();
            if !left.is_empty() {
                with(move |s| {
                    let l2 = label.clone();
                    s.toast_with(&format!("{label} is still running."), "Force stop", move |s| s.stop(left.clone(), l2.clone(), libc::SIGKILL));
                });
            }
        });
    }

    /// Run an action on each process in the background, since it may wait for a password.
    fn each(&mut self, ids: Vec<(i32, u64)>, f: impl Fn((i32, u64)) -> Result<(), String> + Send + 'static, done: impl FnOnce(&mut State) + Send + 'static) {
        bg(
            move || {
                let mut err = None;
                for i in ids {
                    if let Err(e) = f(i) {
                        // After a refused password, do not ask again for every other process.
                        let stop = e.contains("Permission");
                        err = Some(e);
                        if stop {
                            break;
                        }
                    }
                }
                err
            },
            move |s, err| {
                match err {
                    Some(e) if !e.contains("already ended") => s.toast(&e),
                    _ => done(s),
                }
                let _ = s.cmd.send(Cmd::Refresh);
            },
        );
    }

    fn properties(&mut self, p: Proc) {
        let a = sum(std::slice::from_ref(&p), &[0]);
        let mut r: Vec<(String, String)> = vec![];
        let mut add = |k: &str, v: String| {
            if !v.is_empty() {
                r.push((k.into(), v));
            }
        };
        add("Program", p.exe.to_string());
        add("Command line", p.cmd.to_string());
        add("PID", p.pid.to_string());
        add("Started by", self.procs.iter().find(|x| x.pid == p.ppid).map(|x| format!("{} ({})", x.name, x.pid)).unwrap_or_else(|| p.ppid.to_string()));
        add("User", self.user(p.uid).to_string());
        add("Running for", fmt::duration(self.uptime - p.start as f64 / self.hz));
        add("Priority", format!("{} ({})", priority(p.nice), p.nice));
        add("Threads", p.threads.to_string());
        add("Processor", format!("{:.1}%", a.cpu));
        add("Memory", fmt::bytes(p.mem));
        add("Graphics", p.gpu.map(|g| format!("{g:.1}%, {}", fmt::bytes(p.vram.unwrap_or(0.0)))).unwrap_or_else(|| "Not available for this process".into()));
        add("Working folder", std::fs::read_link(format!("/proc/{}/cwd", p.pid)).map(|c| c.to_string_lossy().into_owned()).unwrap_or_default());
        add("Service or app group", crate::sys::read(format!("/proc/{}/cgroup", p.pid)).and_then(|c| c.lines().next()?.rsplit('/').next().map(Into::into)).unwrap_or_default());
        self.ui.global::<Dialog>().set_facts(model(kv(r)));
        self.dialog("props", &p.name, "", "Close", false, |_| Ok(()));
    }
}
