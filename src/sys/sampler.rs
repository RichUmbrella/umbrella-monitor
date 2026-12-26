//! The one background thread that reads the hardware.
use super::*;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub enum Cmd {
    Interval(u32),
    /// Seconds between readings of slow sensors (drives, motherboard).
    SlowInterval(u32),
    Pause(bool),
    /// Nobody is looking: read processes less often.
    Background(bool),
    /// Process names to expose as metrics, for tiles and alerts.
    Watch(Vec<String>),
    Ping(String),
    Refresh,
}

pub struct Snapshot {
    pub time: f64,
    pub infos: Arc<Vec<Info>>,
    pub values: Vec<f32>,
    pub procs: Option<Vec<procs::Proc>>,
    pub hw: Arc<HwFacts>,
}

/// Things the detail pages need that are not numbers over time.
#[derive(Default, PartialEq)]
pub struct HwFacts {
    pub cpu: String,
    pub cores: usize,
    pub threads: usize,
    /// (metric prefix, name, driver, PCI address, VRAM)
    pub gpus: Vec<(String, String, String, String, f64)>,
    /// (device, model, size, mount points)
    pub disks: Vec<(String, String, u64, Vec<String>)>,
    pub system_disk: String,
    /// (interface, description, physical)
    pub nets: Vec<(String, String, bool)>,
}

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

pub fn start(interval: u32, slow: u32, sink: impl FnMut(Snapshot) + Send + 'static) -> Sender<Cmd> {
    #[cfg(feature = "demo")]
    if true {
        return crate::demo::start(sink);
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new().name("sampler".into()).spawn(move || run(rx, interval, slow, sink)).expect("start sampler thread");
    tx
}

fn run(rx: Receiver<Cmd>, mut interval: u32, mut slow: u32, mut sink: impl FnMut(Snapshot)) {
    let mut m = Metrics::default();
    let mut cpu = cpu::Cpu::new(&mut m);
    let mut gpu = gpu::Gpus::new(&mut m);
    let mut mem = mem::Mem::new(&mut m);
    let mut disk = disk::Disks::new(&mut m);
    let mut net = net::Net::new(&mut m);
    let mut sens = sensors::Sensors::new(&mut m);
    let mut procs = procs::Procs::new(cpu.threads);
    m.add("sys.uptime", "System uptime", "System", Cat::Other, Unit::Seconds, None);
    m.add("sys.procs", "Running processes", "System", Cat::Other, Unit::Count, None);
    m.add("sys.threads", "Running threads", "System", Cat::Other, Unit::Count, None);

    let (mut paused, mut background) = (false, false);
    let mut watch: Vec<String> = vec![];
    let mut hw = Arc::new(HwFacts::default());
    let mut last = Instant::now();
    let (mut last_procs, mut last_slow): (Option<Instant>, Option<Instant>) = (None, None);
    let mut first = true;
    loop {
        // The first real readings need two samples, so take the second one quickly.
        let wait = Duration::from_millis(if first { 250 } else { interval as u64 });
        let mut due = last + wait;
        if !m.values.is_empty() && last_procs.is_some() {
            loop {
                let left = if paused { Duration::from_secs(3600) } else { due.saturating_duration_since(Instant::now()) };
                match rx.recv_timeout(left) {
                    Ok(Cmd::Interval(i)) => {
                        interval = i.clamp(250, 60_000);
                        due = last + Duration::from_millis(interval as u64);
                    }
                    Ok(Cmd::SlowInterval(s)) => slow = s.max(1),
                    Ok(Cmd::Pause(p)) => paused = p,
                    Ok(Cmd::Background(b)) => background = b,
                    Ok(Cmd::Watch(w)) => set_watch(&mut m, &mut watch, w),
                    Ok(Cmd::Ping(h)) => net.set_ping(&mut m, &h),
                    Ok(Cmd::Refresh) => break,
                    Err(RecvTimeoutError::Timeout) if paused => {}
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            first = false;
        }
        let t = Instant::now();
        let dt = (t - last).as_secs_f64().max(0.001);
        last = t;
        let is_slow = last_slow.is_none_or(|l| t - l >= Duration::from_secs(slow as u64));
        if is_slow {
            last_slow = Some(t);
            sens.sample(&mut m);
        }
        cpu.sample(&mut m, dt);
        mem.sample(&mut m);
        disk.sample(&mut m, dt, is_slow);
        net.sample(&mut m, dt);

        let every = if background { 5 * interval as u64 } else { 0 };
        let mut list = None;
        if last_procs.is_none_or(|l| t - l >= Duration::from_millis(every)) {
            let pdt = last_procs.map_or(0.0, |l| (t - l).as_secs_f64());
            last_procs = Some(t);
            let (mut v, eng) = procs.sample(pdt);
            let nv = gpu.sample(&mut m, Some(&eng), dt);
            for p in &mut v {
                if let Some((u, b)) = nv.get(&p.pid) {
                    p.gpu = Some(p.gpu.unwrap_or(0.0).max(*u));
                    p.vram = Some(p.vram.unwrap_or(0.0).max(*b));
                }
            }
            m.set("sys.procs", Some(v.iter().filter(|p| !p.kernel).count() as f64));
            m.set("sys.threads", Some(v.iter().map(|p| p.threads as f64).sum()));
            for w in &watch {
                let hit: Vec<_> = v.iter().filter(|p| *p.name == **w).collect();
                let some = |x: f64| (!hit.is_empty()).then_some(x);
                m.set(&format!("proc.{w}.cpu"), some(hit.iter().map(|p| p.cpu as f64).sum()));
                m.set(&format!("proc.{w}.mem"), some(hit.iter().map(|p| p.mem).sum()));
                m.set(&format!("proc.{w}.gpu"), some(hit.iter().filter_map(|p| p.gpu).sum::<f32>().min(100.0) as f64));
            }
            list = Some(v);
        } else {
            gpu.sample(&mut m, None, dt);
        }
        m.set("sys.uptime", read("/proc/uptime").and_then(|u| u.split(' ').next()?.parse().ok()));

        let facts = HwFacts {
            cpu: cpu.model.clone(),
            cores: cpu.cores,
            threads: cpu.threads,
            gpus: gpu.list.iter().map(|g| (g.id.clone(), g.name.clone(), g.driver.clone(), g.pdev.clone(), g.vram)).collect(),
            disks: disk.list.iter().map(|d| (d.name.clone(), d.model.clone(), d.size, d.mounts.clone())).collect(),
            system_disk: disk.system().map(|d| d.name.clone()).unwrap_or_default(),
            nets: net.list.iter().map(|n| (n.name.clone(), n.desc.clone(), n.physical)).collect(),
        };
        if *hw != facts {
            hw = Arc::new(facts);
        }
        sink(Snapshot { time: now(), infos: m.infos.clone(), values: m.values.clone(), procs: list, hw: hw.clone() });
    }
}

fn set_watch(m: &mut Metrics, cur: &mut Vec<String>, new: Vec<String>) {
    for n in &new {
        for (k, name, unit, max) in [("cpu", "CPU", Unit::Percent, Some(100.0)), ("mem", "memory", Unit::Bytes, None), ("gpu", "GPU", Unit::Percent, Some(100.0))] {
            m.add(&format!("proc.{n}.{k}"), &format!("{n}: {name}"), n, Cat::Other, unit, max);
        }
    }
    for gone in cur.iter().filter(|c| !new.contains(c)) {
        for k in ["cpu", "mem", "gpu"] {
            m.missing(&format!("proc.{gone}.{k}"), &format!("{gone}: {k}"), gone, Cat::Other, Unit::Percent, "This process is no longer monitored");
        }
    }
    *cur = new;
}
