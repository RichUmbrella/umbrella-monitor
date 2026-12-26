//! Monitoring backend. Every value comes from the kernel or a driver; a metric that cannot be
//! read is registered as unavailable with the reason, never filled in with a guess.
pub mod cpu;
pub mod disk;
pub mod gpu;
pub mod mem;
pub mod net;
pub mod procs;
pub mod sampler;
pub mod sensors;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

pub fn read(p: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim_end().to_string())
}

pub fn num(p: impl AsRef<Path>) -> Option<f64> {
    read(p)?.trim().parse().ok()
}

/// Names of the entries in a directory, sorted.
pub fn ls(p: impl AsRef<Path>) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    v.sort();
    v
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unit {
    Percent,
    Celsius,
    MHz,
    Watts,
    Bytes,
    /// Bytes per second, storage.
    Rate,
    /// Bytes per second, network (shown in bits or bytes, as the user prefers).
    NetRate,
    Count,
    Ms,
    Seconds,
    Rpm,
    Load,
    /// 1 = passed, 0 = failing.
    Health,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Cat {
    Cpu,
    Gpu,
    Memory,
    Storage,
    Network,
    Sensors,
    Other,
}

impl Cat {
    pub fn name(self) -> &'static str {
        match self {
            Cat::Cpu => "CPU",
            Cat::Gpu => "GPU",
            Cat::Memory => "Memory",
            Cat::Storage => "Storage",
            Cat::Network => "Network",
            Cat::Sensors => "Sensors",
            Cat::Other => "Other",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Info {
    pub id: String,
    pub name: String,
    /// Hardware the value belongs to, e.g. the GPU model.
    pub device: String,
    pub cat: Cat,
    pub unit: Unit,
    /// Natural full scale, when there is one.
    pub max: Option<f32>,
    /// Why the metric cannot be read on this machine.
    pub missing: Option<String>,
}

/// All metrics known on this machine and their latest values (NaN when not readable).
#[derive(Default)]
pub struct Metrics {
    pub infos: Arc<Vec<Info>>,
    index: HashMap<String, usize>,
    pub values: Vec<f32>,
}

impl Metrics {
    pub fn add(&mut self, id: &str, name: &str, device: &str, cat: Cat, unit: Unit, max: Option<f32>) {
        self.push(id, name, device, cat, unit, max, None);
    }

    pub fn missing(&mut self, id: &str, name: &str, device: &str, cat: Cat, unit: Unit, why: &str) {
        self.push(id, name, device, cat, unit, None, Some(why.into()));
    }

    #[allow(clippy::too_many_arguments)]
    fn push(&mut self, id: &str, name: &str, device: &str, cat: Cat, unit: Unit, max: Option<f32>, missing: Option<String>) {
        let info = Info { id: id.into(), name: name.into(), device: device.into(), cat, unit, max, missing };
        let infos = Arc::make_mut(&mut self.infos);
        if let Some(&i) = self.index.get(id) {
            infos[i] = info;
            return;
        }
        self.index.insert(id.into(), infos.len());
        infos.push(info);
        self.values.push(f32::NAN);
    }

    pub fn has(&self, id: &str) -> bool {
        self.index.contains_key(id)
    }

    pub fn set(&mut self, id: &str, v: Option<f64>) {
        if let Some(&i) = self.index.get(id) {
            self.values[i] = v.map_or(f32::NAN, |v| v as f32);
        }
    }

    #[cfg(test)]
    pub fn get(&self, id: &str) -> Option<f32> {
        self.index.get(id).map(|&i| self.values[i]).filter(|v| !v.is_nan())
    }
}

/// Turns a growing counter into a per-second rate.
#[derive(Default, Clone, Copy)]
pub struct Counter(Option<f64>);

impl Counter {
    pub fn rate(&mut self, now: f64, dt: f64) -> Option<f64> {
        let last = self.0.replace(now)?;
        // A counter that went backwards was reset (device replugged, driver reloaded).
        (dt > 0.0 && now >= last).then(|| (now - last) / dt)
    }
}

/// Look up a name in the system PCI id database.
pub fn pci_name(vendor: &str, device: &str) -> Option<(String, String)> {
    let (v, d) = (vendor.trim_start_matches("0x"), device.trim_start_matches("0x"));
    let db = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids", "/usr/share/pci.ids"]
        .iter()
        .find_map(|p| std::fs::read(p).ok())?;
    let db = String::from_utf8_lossy(&db);
    let mut lines = db.lines().skip_while(|l| !l.starts_with(v));
    let vname = lines.next()?.get(4..)?.trim().to_string();
    let dname = lines
        .take_while(|l| l.starts_with('\t') || l.starts_with('#'))
        .find(|l| l.strip_prefix('\t').is_some_and(|l| l.starts_with(d)))
        .map(|l| l[5..].trim().to_string())
        .unwrap_or_else(|| format!("Device {d}"));
    Some((vname, dname))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counter_rates() {
        let mut c = Counter::default();
        assert_eq!(c.rate(100.0, 1.0), None);
        assert_eq!(c.rate(300.0, 2.0), Some(100.0));
        assert_eq!(c.rate(10.0, 1.0), None, "a reset is not a negative rate");
    }
}
