use super::*;

pub fn meminfo() -> HashMap<String, f64> {
    read("/proc/meminfo")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            Some((k.to_string(), v.split_whitespace().next()?.parse::<f64>().ok()? * 1024.0))
        })
        .collect()
}

/// Memory modules as decoded by systemd's udev helper, which needs no root at our side.
pub fn modules() -> Vec<HashMap<String, String>> {
    let s = read("/run/udev/data/+dmi:id").unwrap_or_default();
    let mut out: std::collections::BTreeMap<u32, HashMap<String, String>> = Default::default();
    for l in s.lines() {
        let Some((n, rest)) = l.strip_prefix("E:MEMORY_DEVICE_").and_then(|l| l.split_once('_')) else { continue };
        if let (Ok(n), Some((k, v))) = (n.parse(), rest.split_once('=')) {
            out.entry(n).or_default().insert(k.into(), v.trim().into());
        }
    }
    out.into_values().filter(|d| d.get("PRESENT").is_none_or(|p| p != "0") && d.contains_key("SIZE")).collect()
}

pub struct Mem;

impl Mem {
    pub fn new(m: &mut Metrics) -> Self {
        let i = meminfo();
        let total = i.get("MemTotal").copied().unwrap_or(0.0) as f32;
        let swap = i.get("SwapTotal").copied().unwrap_or(0.0) as f32;
        let mods = modules();
        let kind = mods.first().and_then(|d| d.get("TYPE")).cloned().unwrap_or_default();
        // Installed size when the firmware tells us; the kernel's total leaves out reserved memory.
        let installed: f64 = mods.iter().filter_map(|d| d.get("SIZE")?.parse::<f64>().ok()).sum();
        let dev = format!("{:.0} GB {kind}", installed.max(total as f64) / 1073741824.0).trim_end().to_string();
        let c = Cat::Memory;
        m.add("mem.usage", "RAM usage", &dev, c, Unit::Percent, Some(100.0));
        m.add("mem.used", "Memory in use", &dev, c, Unit::Bytes, Some(total));
        m.add("mem.available", "Available memory", &dev, c, Unit::Bytes, Some(total));
        m.add("mem.cached", "Cached memory", &dev, c, Unit::Bytes, Some(total));
        if swap > 0.0 {
            m.add("mem.swap", "Swap usage", "Swap", c, Unit::Percent, Some(100.0));
            m.add("mem.swapused", "Swap in use", "Swap", c, Unit::Bytes, Some(swap));
        } else {
            m.missing("mem.swap", "Swap usage", "Swap", c, Unit::Percent, "No swap is configured");
        }
        if Path::new("/proc/pressure/memory").exists() {
            m.add("mem.pressure", "Memory pressure (time stalled)", &dev, c, Unit::Percent, Some(100.0));
        } else {
            m.missing("mem.pressure", "Memory pressure", &dev, c, Unit::Percent, "This kernel has no pressure information");
        }
        let speed = mods.iter().find_map(|d| d.get("CONFIGURED_SPEED_MTS").or(d.get("SPEED_MTS"))?.parse::<f64>().ok());
        if let Some(s) = speed {
            m.add("mem.speed", "Speed in MT/s", &dev, c, Unit::Count, None);
            m.set("mem.speed", Some(s));
        } else {
            m.missing("mem.speed", "Speed in MT/s", &dev, c, Unit::Count, "The firmware does not report it");
        }
        Mem
    }

    pub fn sample(&mut self, m: &mut Metrics) {
        let i = meminfo();
        let g = |k: &str| i.get(k).copied().unwrap_or(0.0);
        let (total, avail) = (g("MemTotal").max(1.0), g("MemAvailable"));
        m.set("mem.usage", Some((total - avail) / total * 100.0));
        m.set("mem.used", Some(total - avail));
        m.set("mem.available", Some(avail));
        m.set("mem.cached", Some(g("Cached") + g("Buffers") + g("SReclaimable")));
        let st = g("SwapTotal");
        if st > 0.0 {
            let used = st - g("SwapFree");
            m.set("mem.swap", Some(used / st * 100.0));
            m.set("mem.swapused", Some(used));
        }
        let p = read("/proc/pressure/memory");
        m.set("mem.pressure", p.and_then(|p| p.split("avg10=").nth(1)?.split(' ').next()?.parse().ok()));
    }
}
