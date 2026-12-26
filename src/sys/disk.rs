use super::*;
use std::sync::mpsc;

pub struct Disk {
    pub name: String,
    pub model: String,
    pub size: u64,
    pub mounts: Vec<String>,
    last: Option<[u64; 11]>,
    temp: Option<String>,
}

pub struct Disks {
    pub list: Vec<Disk>,
    ticks: u32,
    smart: mpsc::Receiver<(String, Option<f64>)>,
    ask: mpsc::SyncSender<Vec<String>>,
}

/// Physical disk behind a block device such as `dm-0`, `nvme0n1p3` or `sda5`.
pub fn parent_disk(dev: &str) -> Option<String> {
    let real = std::fs::canonicalize(dev).ok()?;
    let mut name = real.file_name()?.to_str()?.to_string();
    for _ in 0..4 {
        match ls(format!("/sys/class/block/{name}/slaves")).first() {
            Some(s) => name = s.clone(),
            None => break,
        }
    }
    let p = std::fs::canonicalize(format!("/sys/class/block/{name}")).ok()?;
    if p.join("partition").exists() {
        return p.parent()?.file_name()?.to_str().map(Into::into);
    }
    Some(name)
}

/// (mount point, device), one entry per local filesystem.
pub fn mounts() -> Vec<(String, String)> {
    let mut seen = std::collections::HashSet::new();
    read("/proc/self/mounts")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut f = l.split(' ');
            let (dev, mp) = (f.next()?, f.next()?);
            // Network filesystems are skipped: asking them for free space can hang.
            (dev.starts_with("/dev/") && !dev.starts_with("/dev/loop") && !mp.starts_with("/var/lib/snapd") && seen.insert(dev.to_string()))
                .then(|| (mp.replace("\\040", " "), dev.to_string()))
        })
        .collect()
}

/// (total, available) bytes of a filesystem.
pub fn space(mp: &str) -> Option<(f64, f64)> {
    let c = std::ffi::CString::new(mp).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: valid C string and a properly sized output struct.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    Some((s.f_blocks as f64 * s.f_frsize as f64, s.f_bavail as f64 * s.f_frsize as f64))
}

/// Drive self-assessment through UDisks2: 1 healthy, 0 failing.
fn smart(disk: &str) -> Option<f64> {
    let bus = zbus::blocking::Connection::system().ok()?;
    let get = |path: &str, iface: &str, prop: &str| -> Option<zbus::zvariant::OwnedValue> {
        let r = bus.call_method(Some("org.freedesktop.UDisks2"), path, Some("org.freedesktop.DBus.Properties"), "Get", &(iface, prop)).ok()?;
        r.body().deserialize().ok()
    };
    let block = format!("/org/freedesktop/UDisks2/block_devices/{disk}");
    let drive = get(&block, "org.freedesktop.UDisks2.Block", "Drive")?;
    let drive = zbus::zvariant::OwnedObjectPath::try_from(drive).ok()?;
    if let Some(v) = get(&drive, "org.freedesktop.UDisks2.NVMe.Controller", "SmartCriticalWarning") {
        return Vec::<String>::try_from(v).ok().map(|w| if w.is_empty() { 1.0 } else { 0.0 });
    }
    let ata = "org.freedesktop.UDisks2.Drive.Ata";
    if !bool::try_from(get(&drive, ata, "SmartSupported")?).ok()? || !bool::try_from(get(&drive, ata, "SmartEnabled")?).ok()? {
        return None;
    }
    bool::try_from(get(&drive, ata, "SmartFailing")?).ok().map(|f| if f { 0.0 } else { 1.0 })
}

fn stats() -> HashMap<String, [u64; 11]> {
    read("/proc/diskstats").unwrap_or_default().lines().filter_map(parse).collect()
}

fn parse(l: &str) -> Option<(String, [u64; 11])> {
    let mut f = l.split_ascii_whitespace().skip(2);
    let name = f.next()?.to_string();
    let mut a = [0; 11];
    for x in a.iter_mut() {
        *x = f.next()?.parse().ok()?;
    }
    Some((name, a))
}

fn is_disk(n: &str) -> bool {
    !["loop", "zram", "ram", "dm-", "md", "sr", "fd", "nbd"].iter().any(|p| n.starts_with(p))
        && num(format!("/sys/block/{n}/size")).unwrap_or(0.0) > 0.0
}

impl Disks {
    pub fn new(m: &mut Metrics) -> Self {
        let (ask, rx) = mpsc::sync_channel::<Vec<String>>(1);
        let (tx, smart_rx) = mpsc::channel();
        // UDisks can take a while to answer, so it never runs on the sampling thread.
        let _ = std::thread::Builder::new().name("smart".into()).stack_size(256 << 10).spawn(move || {
            while let Ok(names) = rx.recv() {
                for n in names {
                    let h = smart(&n);
                    if tx.send((n, h)).is_err() {
                        return;
                    }
                }
            }
        });
        let mut d = Disks { list: vec![], ticks: 0, smart: smart_rx, ask };
        d.rescan(m);
        d
    }

    fn rescan(&mut self, m: &mut Metrics) {
        let names: Vec<String> = ls("/sys/block").into_iter().filter(|n| is_disk(n)).collect();
        let mounts = mounts();
        let on = |disk: &str| -> Vec<String> {
            mounts.iter().filter(|(_, dev)| parent_disk(dev).as_deref() == Some(disk)).map(|(mp, _)| mp.clone()).collect()
        };
        if names.iter().ne(self.list.iter().map(|d| &d.name)) {
            for gone in self.list.iter().filter(|d| !names.contains(&d.name)) {
                for k in ["util", "read", "write", "latency", "temp", "smart"] {
                    m.set(&format!("disk.{}.{k}", gone.name), None);
                }
            }
            self.list.retain(|d| names.contains(&d.name));
            for n in &names {
                if self.list.iter().any(|d| d.name == *n) {
                    continue;
                }
                let s = format!("/sys/block/{n}");
                let model = read(format!("{s}/device/model")).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).unwrap_or_else(|| n.clone());
                let size = (num(format!("{s}/size")).unwrap_or(0.0) * 512.0) as u64;
                let hw = std::fs::canonicalize(format!("{s}/device")).ok();
                let temp = sensors::hwmons()
                    .into_iter()
                    .find(|(c, d)| (c == "nvme" || c == "drivetemp") && std::fs::canonicalize(format!("{d}/device")).ok() == hw)
                    .map(|(_, d)| format!("{d}/temp1_input"));
                let id = |k: &str| format!("disk.{n}.{k}");
                let c = Cat::Storage;
                m.add(&id("util"), "Active time", &model, c, Unit::Percent, Some(100.0));
                m.add(&id("read"), "Read speed", &model, c, Unit::Rate, None);
                m.add(&id("write"), "Write speed", &model, c, Unit::Rate, None);
                m.add(&id("latency"), "Response time", &model, c, Unit::Ms, None);
                if temp.is_some() {
                    m.add(&id("temp"), "Drive temperature", &model, c, Unit::Celsius, Some(100.0));
                } else {
                    m.missing(&id("temp"), "Drive temperature", &model, c, Unit::Celsius, "This drive has no temperature sensor Linux can read");
                }
                m.missing(&id("smart"), "SMART health", &model, c, Unit::Health, "This drive does not report SMART health");
                self.list.push(Disk { name: n.clone(), model, size, mounts: vec![], last: None, temp });
            }
            self.list.sort_by(|a, b| a.name.cmp(&b.name));
        }
        for d in &mut self.list {
            d.mounts = on(&d.name);
        }
        for (mp, _) in &mounts {
            let id = format!("fs.{mp}");
            if !m.has(&format!("{id}.used")) {
                let total = space(mp).map(|s| s.0 as f32);
                m.add(&format!("{id}.used"), &format!("Space used on {mp}"), mp, Cat::Storage, Unit::Percent, Some(100.0));
                m.add(&format!("{id}.free"), &format!("Free space on {mp}"), mp, Cat::Storage, Unit::Bytes, total);
            }
            let s = space(mp).filter(|s| s.0 > 0.0);
            m.set(&format!("{id}.used"), s.map(|(t, a)| (t - a) / t * 100.0));
            m.set(&format!("{id}.free"), s.map(|(_, a)| a));
        }
        // A filesystem that was unmounted has no value any more.
        let gone: Vec<String> = m
            .infos
            .iter()
            .filter(|i| i.id.starts_with("fs.") && !mounts.iter().any(|(mp, _)| *mp == i.device))
            .map(|i| i.id.clone())
            .collect();
        for g in gone {
            m.set(&g, None);
        }
    }

    /// The disk the system is installed on.
    pub fn system(&self) -> Option<&Disk> {
        self.list.iter().find(|d| d.mounts.iter().any(|x| x == "/")).or(self.list.first())
    }

    pub fn sample(&mut self, m: &mut Metrics, dt: f64, slow: bool) {
        if slow && self.ticks > 0 {
            self.rescan(m);
        }
        if self.ticks % 300 == 0 {
            let _ = self.ask.try_send(self.list.iter().map(|d| d.name.clone()).collect());
        }
        self.ticks += 1;
        while let Ok((n, h)) = self.smart.try_recv() {
            let id = format!("disk.{n}.smart");
            if h.is_some() {
                if let Some(d) = self.list.iter().find(|d| d.name == n) {
                    m.add(&id, "SMART health", &d.model, Cat::Storage, Unit::Health, Some(1.0));
                }
            }
            m.set(&id, h);
        }
        let all = stats();
        for d in &mut self.list {
            let Some(now) = all.get(&d.name) else { continue };
            if let Some(l) = d.last {
                let diff = |i: usize| now[i].saturating_sub(l[i]) as f64;
                let id = |k: &str| format!("disk.{}.{k}", d.name);
                m.set(&id("util"), Some((diff(9) / (dt * 1000.0) * 100.0).min(100.0)));
                m.set(&id("read"), Some(diff(2) * 512.0 / dt));
                m.set(&id("write"), Some(diff(6) * 512.0 / dt));
                let ios = diff(0) + diff(4);
                m.set(&id("latency"), Some(if ios > 0.0 { (diff(3) + diff(7)) / ios } else { 0.0 }));
            }
            d.last = Some(*now);
            // Asking an NVMe drive for its temperature is slow, so do it less often.
            if let (true, Some(t)) = (slow, &d.temp) {
                m.set(&format!("disk.{}.temp", d.name), num(t).map(|v| v / 1000.0));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn diskstats_line() {
        let (n, a) = super::parse(" 259 0 nvme0n1 10 1 2048 7 20 2 4096 9 0 30 16 0 0 0 0 5 6").unwrap();
        assert_eq!((n.as_str(), a[2], a[6], a[9]), ("nvme0n1", 2048, 4096, 30));
    }
}
