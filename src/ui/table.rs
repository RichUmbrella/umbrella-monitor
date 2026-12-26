//! One table implementation for processes, services, startup apps and users. The model formats
//! only rows that are on screen, so thousands of processes cost no more than a screenful.
use crate::config::Col;
use crate::{Cell, Row};
use slint::{Image, Model, ModelNotify, ModelRc, ModelTracker, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, PartialEq, Debug)]
pub enum Val {
    None,
    Text(Arc<str>),
    Dim(Arc<str>),
    /// value, how to write it, heat 0..1
    Num(f64, Fmt, f32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fmt {
    Pct,
    MB,
    MBs,
    Net,
    Int,
    Span,
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut o = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            o.push(',');
        }
        o.push(c);
    }
    o
}

fn one(v: f64) -> String {
    if v < 0.05 { "0".into() } else { format!("{v:.1}") }
}

impl Val {
    pub fn text(&self) -> String {
        match self {
            Val::None => "N/A".into(),
            Val::Text(s) | Val::Dim(s) => s.to_string(),
            Val::Num(v, f, _) => match f {
                Fmt::Pct => format!("{}%", one(*v)),
                Fmt::MB if *v < 1048576.0 => format!("{} MB", one(v / 1048576.0)),
                Fmt::MB => format!("{} MB", thousands((v / 1048576.0).round() as u64)),
                Fmt::MBs => format!("{} MB/s", one(v / 1048576.0)),
                Fmt::Net if crate::fmt::NET_BYTES.load(std::sync::atomic::Ordering::Relaxed) => format!("{} MB/s", one(v / 1048576.0)),
                Fmt::Net => format!("{} Mbps", one(v * 8e-6)),
                Fmt::Int => format!("{v:.0}"),
                Fmt::Span => crate::fmt::duration(*v),
            },
        }
    }
    fn cell(&self) -> Cell {
        let heat = if let Val::Num(_, _, h) = self { *h } else { 0.0 };
        Cell { text: self.text().into(), heat, dim: matches!(self, Val::None | Val::Dim(_)) }
    }
    pub fn cmp(&self, o: &Val) -> std::cmp::Ordering {
        use std::cmp::Ordering::*;
        match (self, o) {
            (Val::Num(a, ..), Val::Num(b, ..)) => a.total_cmp(b),
            (Val::Text(a) | Val::Dim(a), Val::Text(b) | Val::Dim(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
            (Val::None, Val::None) => Equal,
            // Unknown sorts below everything known.
            (Val::None, _) => Less,
            (_, Val::None) => Greater,
            (Val::Num(..), _) => Less,
            _ => Greater,
        }
    }
}

#[derive(Clone)]
pub struct Line {
    pub key: String,
    pub name: SharedString,
    pub icon: Image,
    pub depth: i32,
    pub group: bool,
    pub open: bool,
    pub selected: bool,
    pub pinned: bool,
    pub state: SharedString,
    pub vals: Vec<Val>,
}

impl Line {
    fn same(&self, o: &Line) -> bool {
        self.key == o.key && self.name == o.name && self.depth == o.depth && self.group == o.group && self.open == o.open && self.selected == o.selected && self.pinned == o.pinned && self.state == o.state
    }
}

#[derive(Default)]
pub struct Lines {
    rows: RefCell<Vec<Line>>,
    cells: RefCell<Vec<Option<Rc<VecModel<Cell>>>>>,
    notify: ModelNotify,
}

impl Model for Lines {
    type Data = Row;
    fn row_count(&self) -> usize {
        self.rows.borrow().len()
    }
    fn row_data(&self, i: usize) -> Option<Row> {
        let rows = self.rows.borrow();
        let l = rows.get(i)?;
        let mut cells = self.cells.borrow_mut();
        if cells.len() <= i {
            cells.resize(i + 1, None);
        }
        let c = cells[i].get_or_insert_with(|| Rc::new(VecModel::from(l.vals.iter().map(Val::cell).collect::<Vec<_>>()))).clone();
        Some(Row {
            key: l.key.as_str().into(),
            name: l.name.clone(),
            icon: l.icon.clone(),
            depth: l.depth,
            group: l.group,
            open: l.open,
            selected: l.selected,
            pinned: l.pinned,
            state: l.state.clone(),
            cells: ModelRc::from(c as Rc<dyn Model<Data = Cell>>),
        })
    }
    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

impl Lines {
    pub fn put(&self, new: Vec<Line>) {
        let old = self.rows.replace(new);
        let (n, o) = (self.rows.borrow().len(), old.len());
        let width = |v: &[Line]| v.first().map(|l| l.vals.len());
        if width(&old) != width(&self.rows.borrow()) {
            self.cells.borrow_mut().clear();
            self.notify.reset();
            return;
        }
        // Rewrite the cells of rows that have been shown, in place.
        let live: Vec<(usize, Rc<VecModel<Cell>>)> = {
            let mut c = self.cells.borrow_mut();
            c.truncate(n);
            c.iter().enumerate().filter_map(|(i, c)| Some((i, c.clone()?))).collect()
        };
        for (i, m) in live {
            let vals = self.rows.borrow()[i].vals.clone();
            for (j, v) in vals.iter().enumerate() {
                let c = v.cell();
                if m.row_data(j).as_ref() != Some(&c) {
                    m.set_row_data(j, c);
                }
            }
        }
        let changed: Vec<usize> = { self.rows.borrow().iter().zip(&old).enumerate().filter(|(_, (a, b))| !a.same(b)).map(|x| x.0).collect() };
        for i in changed {
            self.notify.row_changed(i);
        }
        if n > o {
            self.notify.row_added(o, n - o);
        } else if n < o {
            self.notify.row_removed(n, o - n);
        }
    }
    pub fn key(&self, i: usize) -> Option<String> {
        self.rows.borrow().get(i).map(|l| l.key.clone())
    }
    pub fn with<R>(&self, f: impl FnOnce(&[Line]) -> R) -> R {
        f(&self.rows.borrow())
    }
}

pub struct Def {
    pub id: &'static str,
    pub title: &'static str,
    pub w: f32,
    pub left: bool,
    pub on: bool,
}

const fn d(id: &'static str, title: &'static str, w: f32, left: bool, on: bool) -> Def {
    Def { id, title, w, left, on }
}

static PROCS: &[Def] = &[
    d("status", "Status", 120.0, true, true),
    d("cpu", "CPU", 125.0, false, true),
    d("mem", "Memory", 140.0, false, true),
    d("disk", "Disk", 140.0, false, true),
    d("net", "Network", 140.0, false, true),
    d("gpu", "GPU", 130.0, false, true),
    d("vram", "GPU memory", 130.0, false, false),
    d("pid", "PID", 90.0, false, false),
    d("user", "User", 120.0, true, false),
    d("prio", "Priority", 120.0, true, false),
    d("time", "Running time", 130.0, false, false),
    d("threads", "Threads", 90.0, false, false),
    d("path", "Program path", 280.0, true, false),
];
static DETAILS: &[Def] = &[
    d("pid", "PID", 90.0, false, true),
    d("status", "Status", 110.0, true, true),
    d("user", "User", 120.0, true, true),
    d("cpu", "CPU", 85.0, false, true),
    d("mem", "Memory", 105.0, false, true),
    d("gpu", "GPU", 85.0, false, true),
    d("vram", "GPU memory", 115.0, false, true),
    d("read", "Disk read", 110.0, false, true),
    d("write", "Disk write", 110.0, false, true),
    d("down", "Download", 110.0, false, false),
    d("up", "Upload", 110.0, false, false),
    d("threads", "Threads", 90.0, false, true),
    d("prio", "Priority", 115.0, true, true),
    d("time", "Running time", 125.0, false, true),
    d("ppid", "Parent PID", 100.0, false, false),
    d("path", "Program path", 300.0, true, true),
    d("cmd", "Command line", 420.0, true, false),
];
static USERS: &[Def] = &[
    d("status", "Status", 110.0, true, true),
    d("session", "Session", 260.0, true, true),
    d("cpu", "CPU", 110.0, false, true),
    d("mem", "Memory", 125.0, false, true),
    d("disk", "Disk", 125.0, false, true),
    d("net", "Network", 125.0, false, true),
    d("gpu", "GPU", 110.0, false, true),
];
static SERVICES: &[Def] = &[
    d("status", "Status", 120.0, true, true), d("enabled", "Startup", 110.0, true, true), d("scope", "Scope", 90.0, true, true), d("desc", "Description", 320.0, true, true)
];
static STARTUP: &[Def] = &[
    d("status", "Status", 110.0, true, true), d("scope", "Installed for", 140.0, true, true), d("cmd", "Command", 460.0, true, true)
];
static APPS: &[Def] = &[
    d("cpu", "Average CPU", 130.0, false, true),
    d("cpumax", "Peak CPU", 120.0, false, true),
    d("mem", "Average memory", 150.0, false, true),
    d("memmax", "Peak memory", 140.0, false, true),
    d("gpu", "Average GPU", 130.0, false, true),
    d("time", "Time among busiest", 170.0, false, true),
];

pub fn defs(table: &str) -> &'static [Def] {
    match table {
        "procs" => PROCS,
        "details" => DETAILS,
        "users" => USERS,
        "services" => SERVICES,
        "startup" => STARTUP,
        _ => APPS,
    }
}

pub fn def(table: &str, id: &str) -> Option<&'static Def> {
    defs(table).iter().find(|c| c.id == id)
}

/// Saved columns, repaired: unknown ones dropped, new ones added at the end.
pub fn columns(table: &str, saved: Option<&Vec<Col>>) -> Vec<Col> {
    let mut v: Vec<Col> = saved.into_iter().flatten().filter(|c| def(table, &c.id).is_some()).cloned().collect();
    for c in defs(table) {
        if !v.iter().any(|x| x.id == c.id) {
            v.push(Col { id: c.id.into(), w: c.w, on: c.on });
        }
    }
    let mut seen = HashSet::new();
    v.retain(|c| seen.insert(c.id.clone()));
    v.iter_mut().for_each(|c| c.w = if c.w.is_finite() { c.w.clamp(60.0, 1200.0) } else { 120.0 });
    v
}

pub struct Table {
    pub id: &'static str,
    pub cols: Vec<Col>,
    pub sort: (String, bool),
    pub selected: HashSet<String>,
    pub open: HashSet<String>,
    pub anchor: Option<String>,
    pub cursor: Option<String>,
    pub lines: Rc<Lines>,
}

impl Table {
    pub fn new(id: &'static str, cfg: &crate::config::Config) -> Self {
        let sort = cfg.sort.get(id).cloned().unwrap_or_else(|| if ["procs", "details", "users", "apps"].contains(&id) { ("cpu".into(), true) } else { ("name".into(), false) });
        Table { id, cols: columns(id, cfg.columns.get(id)), sort, selected: HashSet::new(), open: HashSet::new(), anchor: None, cursor: None, lines: Rc::new(Lines::default()) }
    }
    pub fn shown(&self) -> impl Iterator<Item = &Col> {
        self.cols.iter().filter(|c| c.on)
    }
    pub fn sort_by(&mut self, col: &str) {
        if self.sort.0 == col {
            self.sort.1 = !self.sort.1;
        } else {
            // Numbers are most useful from the top down, names from A to Z.
            self.sort = (col.into(), def(self.id, col).is_some_and(|d| !d.left));
        }
    }
    /// Drop a dragged heading where its centre landed.
    pub fn shift(&mut self, col: &str, dx: f32) {
        let mut x = 0.0;
        let mut mids = vec![];
        let mut me = None;
        for c in self.shown() {
            if c.id == col {
                me = Some(x + c.w / 2.0 + dx);
            } else {
                mids.push((c.id.clone(), x + c.w / 2.0));
            }
            x += c.w;
        }
        let (Some(me), Some(i)) = (me, self.cols.iter().position(|c| c.id == col)) else { return };
        let next = mids.into_iter().find(|m| m.1 > me).map(|m| m.0);
        let c = self.cols.remove(i);
        let at = next.and_then(|n| self.cols.iter().position(|c| c.id == n)).unwrap_or(self.cols.len());
        self.cols.insert(at, c);
    }
    pub fn press(&mut self, i: usize, ctrl: bool, shift: bool, right: bool) {
        let Some(key) = self.lines.key(i) else { return };
        self.cursor = Some(key.clone());
        if right {
            if !self.selected.contains(&key) {
                self.selected = HashSet::from([key.clone()]);
                self.anchor = Some(key);
            }
        } else if shift {
            let a = self.lines.with(|l| l.iter().position(|l| Some(&l.key) == self.anchor.as_ref())).unwrap_or(i);
            self.selected = self.lines.with(|l| l[a.min(i)..=a.max(i)].iter().map(|l| l.key.clone()).collect());
        } else if ctrl {
            if !self.selected.remove(&key) {
                self.selected.insert(key.clone());
            }
            self.anchor = Some(key);
        } else {
            self.selected = HashSet::from([key.clone()]);
            self.anchor = Some(key);
        }
    }
    pub fn cursor_row(&self) -> Option<usize> {
        self.lines.with(|l| l.iter().position(|l| Some(&l.key) == self.cursor.as_ref()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cell_text() {
        assert_eq!(Val::Num(3248.0 * 1048576.0, Fmt::MB, 0.0).text(), "3,248 MB");
        assert_eq!(Val::Num(10.84, Fmt::Pct, 0.0).text(), "10.8%");
        assert_eq!(Val::Num(0.01, Fmt::MBs, 0.0).text(), "0 MB/s");
        assert_eq!(Val::None.text(), "N/A");
    }
    #[test]
    fn moving_columns() {
        let mut t = Table::new("procs", &Default::default());
        let ids = |t: &Table| t.shown().map(|c| c.id.clone()).collect::<Vec<_>>();
        let net = t.shown().find(|c| c.id == "net").unwrap().w;
        t.shift("gpu", -net - 1.0);
        assert_eq!(ids(&t), ["status", "cpu", "mem", "disk", "gpu", "net"]);
        t.shift("gpu", -9999.0);
        assert_eq!(ids(&t), ["gpu", "status", "cpu", "mem", "disk", "net"]);
        t.shift("gpu", 9999.0);
        assert_eq!(ids(&t).last().unwrap(), "gpu");
    }
    #[test]
    fn saved_columns_survive_updates() {
        let c = columns("procs", Some(&vec![Col { id: "mem".into(), w: 5.0, on: false }, Col { id: "gone".into(), w: 1.0, on: true }]));
        assert_eq!((c[0].id.as_str(), c[0].w, c[0].on, c.len()), ("mem", 60.0, false, defs("procs").len()));
    }
}
