//! Process sampling from /proc.
use super::gpu::Engines;
use super::*;
use std::io::Read;
use std::os::unix::fs::MetadataExt;

#[derive(Clone, Debug)]
pub struct Proc {
    pub pid: i32,
    pub ppid: i32,
    /// Start time in clock ticks since boot. Together with the pid it names one process for good.
    pub start: u64,
    pub name: Arc<str>,
    pub exe: Arc<str>,
    pub cmd: Arc<str>,
    pub uid: u32,
    /// systemd application id of the launching app, "" when there is none.
    pub app: Arc<str>,
    pub state: char,
    pub nice: i32,
    pub threads: u32,
    pub kernel: bool,
    /// Share of the whole processor, 0 to 100.
    pub cpu: f32,
    /// Memory that belongs to this process alone.
    pub mem: f64,
    // None: Linux does not let us read it (another user's process).
    pub read: Option<f64>,
    pub write: Option<f64>,
    pub down: Option<f64>,
    pub up: Option<f64>,
    pub gpu: Option<f32>,
    pub vram: Option<f64>,
}

struct Entry {
    p: Proc,
    comm: String,
    seen: u32,
    jiffies: u64,
    io: Option<(u64, u64)>,
    drm: Vec<String>,
    socks: Vec<u64>,
    engines: HashMap<(u64, String), u64>,
    fds_ok: bool,
}

pub struct Procs {
    map: HashMap<i32, Entry>,
    tick: u32,
    threads: f64,
    hz: f64,
    page: f64,
    buf: Vec<u8>,
    socks: HashMap<u64, (u64, u64)>,
}

struct Stat {
    comm: String,
    state: char,
    ppid: i32,
    jiffies: u64,
    nice: i32,
    threads: u32,
    start: u64,
}

fn parse_stat(s: &str) -> Option<Stat> {
    // The name is in brackets and may itself contain brackets and spaces.
    let (a, b) = (s.find('(')?, s.rfind(')')?);
    let f: Vec<&str> = s.get(b + 2..)?.split_ascii_whitespace().collect();
    let n = |i: usize| f.get(i).and_then(|x| x.parse::<u64>().ok());
    Some(Stat {
        comm: s[a + 1..b].into(),
        state: f.first()?.chars().next()?,
        ppid: f.get(1)?.parse().ok()?,
        jiffies: n(11)? + n(12)?,
        nice: f.get(16)?.parse().ok()?,
        threads: n(17)? as u32,
        start: n(19)?,
    })
}

/// Start time of a running process, used to make sure a pid was not reused.
pub fn start_time(pid: i32) -> Option<u64> {
    parse_stat(&read(format!("/proc/{pid}/stat"))?).map(|s| s.start)
}

/// "app-org.kde.konsole-1234.scope" -> "org.kde.konsole"
pub fn app_id(cgroup: &str) -> Option<String> {
    let unit = cgroup.trim().rsplit('/').find(|u| u.starts_with("app-") && !u.ends_with(".slice"))?;
    let u = unit.strip_prefix("app-")?;
    let (u, scope) = match u.strip_suffix(".scope") {
        Some(u) => (u, true),
        None => (u.strip_suffix(".service")?, false),
    };
    let mut u = u.split('@').next()?;
    if scope {
        u = u.rsplit_once('-').filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_hexdigit())).map_or(u, |x| x.0);
    }
    let u = u.replace("\\x2d", "-").replace("\\x20", " ").replace("\\x40", "@");
    let u = ["flatpak-", "gnome-", "kde-"].iter().find_map(|p| u.strip_prefix(p)).unwrap_or(&u);
    Some(u.to_string())
}

fn base(p: &str) -> &str {
    p.trim_end_matches(" (deleted)").rsplit('/').next().unwrap_or(p)
}

/// The kernel cuts names at 15 characters; recover the full one from the program path.
fn full_name(comm: &str, exe: &str, cmd: &str) -> String {
    if comm.len() >= 15 {
        // The kernel keeps 15 characters. Scripts carry their name in the second argument.
        let mut args = cmd.split(' ').map(base);
        for c in [base(exe), args.next().unwrap_or(""), args.next().unwrap_or("")] {
            if c.starts_with(comm) {
                return c.into();
            }
        }
    }
    // Some engines rename their main thread ("Unity Main Thre"); the program's own name says more.
    let win = cmd.split(".exe").next().filter(|_| cmd.contains(".exe")).map(|c| format!("{}.exe", c.rsplit(['\\', '/']).next().unwrap_or("")));
    match win {
        _ if !comm.contains(' ') || comm.starts_with('(') || exe.is_empty() => comm.into(),
        Some(w) => w,
        None => base(exe).into(),
    }
}

impl Procs {
    pub fn new(threads: usize) -> Self {
        // SAFETY: plain queries.
        let (hz, page) = unsafe { (libc::sysconf(libc::_SC_CLK_TCK) as f64, libc::sysconf(libc::_SC_PAGESIZE) as f64) };
        Procs { map: HashMap::new(), tick: 0, threads: threads as f64, hz, page, buf: Vec::with_capacity(4096), socks: HashMap::new() }
    }

    fn slurp(&mut self, path: &str) -> Option<&str> {
        self.buf.clear();
        std::fs::File::open(path).ok()?.read_to_end(&mut self.buf).ok()?;
        std::str::from_utf8(&self.buf).ok()
    }

    pub fn sample(&mut self, dt: f64) -> (Vec<Proc>, Engines) {
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        let mut eng = Engines::new();
        let socks = net::tcp_sockets();
        let me = unsafe { libc::getuid() };
        for pid in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = pid.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else { continue };
            // Names may hold any bytes, so this one file is decoded leniently.
            self.buf.clear();
            let ok = std::fs::File::open(format!("/proc/{pid}/stat")).and_then(|mut f| f.read_to_end(&mut self.buf));
            if ok.is_err() {
                continue;
            }
            let Some(st) = parse_stat(&String::from_utf8_lossy(&self.buf)) else { continue };
            let new = self.map.get(&pid).is_none_or(|e| e.p.start != st.start);
            if new {
                let e = self.describe(pid, &st);
                self.map.insert(pid, e);
            }
            let page = self.page;
            let kernel = self.map[&pid].p.kernel;
            let mem = if kernel { 0.0 } else {
                self.slurp(&format!("/proc/{pid}/statm"))
                    .and_then(|s| {
                        let mut f = s.split(' ').skip(1).map(|x| x.parse::<f64>().unwrap_or(0.0));
                        Some((f.next()? - f.next()?).max(0.0) * page)
                    })
                    .unwrap_or(0.0)
            };
            let own = !kernel && (self.map[&pid].p.uid == me || me == 0);
            let io = if own {
                self.slurp(&format!("/proc/{pid}/io")).and_then(|s| {
                    let g = |k: &str| s.lines().find_map(|l| l.strip_prefix(k))?.trim().parse::<u64>().ok();
                    Some((g("read_bytes:")?, g("write_bytes:")?))
                })
            } else {
                None
            };
            let e = self.map.get_mut(&pid).unwrap();
            e.seen = tick;
            // A program that replaced itself (exec) keeps its pid but gets a new name.
            if !new && e.comm != st.comm {
                e.comm = st.comm.clone();
                let exe = link(pid);
                let cmd = cmdline(pid);
                e.p.name = full_name(&st.comm, &exe, &cmd).into();
                e.p.exe = exe.into();
                e.p.cmd = cmd.into();
            }
            e.p.cpu = if new || dt <= 0.0 { 0.0 } else {
                (st.jiffies.saturating_sub(e.jiffies) as f64 / self.hz / dt / self.threads * 100.0).min(100.0) as f32
            };
            e.jiffies = st.jiffies;
            e.p.mem = mem;
            (e.p.state, e.p.nice, e.p.threads, e.p.ppid) = (st.state, st.nice, st.threads, st.ppid);
            let rate = |a: u64, b: u64| if dt > 0.0 { b.saturating_sub(a) as f64 / dt } else { 0.0 };
            match (e.io, io) {
                (Some(a), Some(b)) => (e.p.read, e.p.write) = (Some(rate(a.0, b.0)), Some(rate(a.1, b.1))),
                (None, Some(_)) => (e.p.read, e.p.write) = (Some(0.0), Some(0.0)),
                _ => (e.p.read, e.p.write) = (None, None),
            }
            e.io = io;
            if !own {
                continue;
            }
            // Listing descriptors is the costly part, so each process gets a turn every 4th round.
            if new || (pid as u32).wrapping_add(tick) % 4 == 0 {
                scan_fds(pid, e);
            }
            if e.fds_ok {
                let (mut up, mut down) = (0.0, 0.0);
                for s in &e.socks {
                    if let (Some(a), Some(b)) = (self.socks.get(s), socks.get(s)) {
                        up += rate(a.0, b.0);
                        down += rate(a.1, b.1);
                    }
                }
                (e.p.up, e.p.down) = (Some(up), Some(down));
                gpu_use(e, dt, &mut eng);
            }
        }
        self.map.retain(|_, e| e.seen == tick);
        self.socks = socks;
        (self.map.values().map(|e| e.p.clone()).collect(), eng)
    }

    fn describe(&self, pid: i32, st: &Stat) -> Entry {
        let kernel = pid == 2 || st.ppid == 2;
        let (exe, cmd) = if kernel { Default::default() } else { (link(pid), cmdline(pid)) };
        let cg = if kernel { None } else { read(format!("/proc/{pid}/cgroup")) };
        let p = Proc {
            pid,
            ppid: st.ppid,
            start: st.start,
            name: full_name(&st.comm, &exe, &cmd).into(),
            exe: exe.into(),
            cmd: cmd.into(),
            uid: std::fs::metadata(format!("/proc/{pid}")).map(|m| m.uid()).unwrap_or(0),
            app: cg.and_then(|c| app_id(c.lines().next()?)).unwrap_or_default().into(),
            state: st.state,
            nice: st.nice,
            threads: st.threads,
            kernel,
            cpu: 0.0,
            mem: 0.0,
            read: None,
            write: None,
            down: None,
            up: None,
            gpu: None,
            vram: None,
        };
        Entry { p, comm: st.comm.clone(), seen: 0, jiffies: st.jiffies, io: None, drm: vec![], socks: vec![], engines: HashMap::new(), fds_ok: false }
    }
}

fn link(pid: i32) -> String {
    std::fs::read_link(format!("/proc/{pid}/exe")).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

fn cmdline(pid: i32) -> String {
    let b = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    String::from_utf8_lossy(&b).trim_end_matches('\0').replace('\0', " ")
}

fn scan_fds(pid: i32, e: &mut Entry) {
    e.drm.clear();
    e.socks.clear();
    let dir = format!("/proc/{pid}/fd");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        e.fds_ok = false;
        return;
    };
    e.fds_ok = true;
    for f in rd.flatten() {
        let Ok(t) = std::fs::read_link(f.path()) else { continue };
        let Some(t) = t.to_str() else { continue };
        if let Some(i) = t.strip_prefix("socket:[") {
            e.socks.extend(i.trim_end_matches(']').parse::<u64>());
        } else if t.starts_with("/dev/dri/") {
            e.drm.push(f.file_name().to_string_lossy().into_owned());
        }
    }
}

fn mem_kib(v: &str) -> f64 {
    let mut p = v.split_whitespace();
    let n: f64 = p.next().and_then(|x| x.parse().ok()).unwrap_or(0.0);
    n * match p.next() {
        Some("KiB") => 1024.0,
        Some("MiB") => 1048576.0,
        _ => 1.0,
    }
}

fn gpu_use(e: &mut Entry, dt: f64, eng: &mut Engines) {
    let mut seen = std::collections::HashSet::new();
    let (mut vram, mut per) = (0.0, HashMap::<String, f64>::new());
    for fd in &e.drm {
        let Some(s) = read(format!("/proc/{}/fdinfo/{fd}", e.p.pid)) else { continue };
        let get = |k: &str| s.lines().find_map(|l| l.strip_prefix(k)).map(str::trim);
        let Some(client) = get("drm-client-id:").and_then(|c| c.parse::<u64>().ok()) else { continue };
        // Duplicated descriptors report the same client again.
        if !seen.insert(client) {
            continue;
        }
        let pdev = get("drm-pdev:").unwrap_or("").to_string();
        vram += get("drm-resident-vram:").or(get("drm-memory-vram:")).or(get("drm-resident-local0:")).map_or(0.0, mem_kib);
        for l in s.lines() {
            let Some((name, v)) = l.strip_prefix("drm-engine-").and_then(|l| l.split_once(':')) else { continue };
            let Some(ns) = v.trim().strip_suffix(" ns").and_then(|v| v.parse::<u64>().ok()) else { continue };
            if let Some(old) = e.engines.insert((client, name.into()), ns) {
                if dt > 0.0 {
                    let pct = ns.saturating_sub(old) as f64 / 1e9 / dt * 100.0;
                    *per.entry(name.into()).or_default() += pct;
                    *eng.entry((pdev.clone(), name.into())).or_default() += pct;
                }
            }
        }
    }
    e.engines.retain(|(c, _), _| seen.contains(c));
    // Like Windows, show the busiest engine: that is the one limiting the process.
    e.p.gpu = Some(per.values().cloned().fold(0.0, f64::max).min(100.0) as f32);
    e.p.vram = Some(vram);
}

#[cfg(test)]
mod tests {
    #[test]
    fn long_names_are_completed() {
        let f = super::full_name;
        assert_eq!(f("input-remapper-", "", "/usr/bin/python3 /usr/bin/input-remapper-service"), "input-remapper-service");
        assert_eq!(f("Unity Main Thre", "/g/Game.x86_64", "/g/Game.x86_64"), "Game.x86_64");
        assert_eq!(f("bash", "/usr/bin/bash", "bash"), "bash");
    }

    use super::*;
    #[test]
    fn stat_with_odd_name() {
        let s = parse_stat("42 (a) b (c) S 7 1 1 0 -1 0 0 0 0 0 10 5 0 0 20 -5 3 0 999 0 0").unwrap();
        assert_eq!((s.comm.as_str(), s.state, s.ppid, s.jiffies, s.nice, s.threads, s.start), ("a) b (c", 'S', 7, 15, -5, 3, 999));
    }
    #[test]
    fn app_ids() {
        let a = |s: &str| app_id(s);
        assert_eq!(a("0::/user.slice/user@1000.service/app.slice/app-org.kde.konsole-1234.scope").as_deref(), Some("org.kde.konsole"));
        assert_eq!(a("0::/app.slice/app-blueman@autostart.service").as_deref(), Some("blueman"));
        assert_eq!(a("0::/app.slice/app-code\\x2doss@ab12.service").as_deref(), Some("code-oss"));
        assert_eq!(a("0::/system.slice/sshd.service"), None);
    }
    #[test]
    fn sees_itself() {
        let mut p = Procs::new(1);
        p.sample(0.0);
        let t = std::time::Instant::now();
        while t.elapsed().as_millis() < 300 {}
        let (v, _) = p.sample(t.elapsed().as_secs_f64());
        let me = v.iter().find(|x| x.pid == std::process::id() as i32).unwrap();
        assert!(me.cpu > 50.0 && me.mem > 0.0, "cpu {} mem {}", me.cpu, me.mem);
    }
}
