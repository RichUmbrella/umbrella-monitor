use super::*;

pub struct Cpu {
    last: Vec<(u64, u64)>,
    pub threads: usize,
    pub cores: usize,
    pub model: String,
    temp: Option<String>,
    rapl: Option<String>,
    energy: Counter,
}

/// (busy, total) jiffies from one `cpu` line of /proc/stat.
fn parse_line(l: &str) -> Option<(u64, u64)> {
    let v: Vec<u64> = l.split_ascii_whitespace().skip(1).take(8).filter_map(|x| x.parse().ok()).collect();
    if v.len() < 5 {
        return None;
    }
    let total = v.iter().sum();
    Some((total - v[3] - v[4], total))
}

fn percent(a: (u64, u64), b: (u64, u64)) -> f64 {
    let total = b.1.saturating_sub(a.1);
    if total == 0 {
        return 0.0;
    }
    (b.0.saturating_sub(a.0) as f64 / total as f64 * 100.0).min(100.0)
}

pub fn model() -> String {
    let s = read("/proc/cpuinfo").unwrap_or_default();
    let name = s
        .lines()
        .find(|l| l.starts_with("model name") || l.starts_with("Hardware"))
        .and_then(|l| l.split(':').nth(1))
        .unwrap_or("Processor");
    let name = name.replace("(R)", "").replace("(TM)", "").replace("Processor", "");
    let name = name.split(" with ").next().unwrap_or("").split('@').next().unwrap_or("");
    // "AMD Ryzen 5 3600 6-Core" -> "AMD Ryzen 5 3600"
    name.split_whitespace().filter(|w| !w.ends_with("-Core") && *w != "CPU").collect::<Vec<_>>().join(" ")
}

impl Cpu {
    pub fn new(m: &mut Metrics) -> Self {
        let threads = parse(&read("/proc/stat").unwrap_or_default()).len().saturating_sub(1).max(1);
        let mut ids = std::collections::HashSet::new();
        for i in 0..threads {
            let t = format!("/sys/devices/system/cpu/cpu{i}/topology");
            ids.insert((read(format!("{t}/physical_package_id")), read(format!("{t}/core_id"))));
        }
        let cores = ids.len().max(1);
        let model = model();
        let max = (0..threads)
            .filter_map(|i| num(format!("/sys/devices/system/cpu/cpu{i}/cpufreq/cpuinfo_max_freq")))
            .fold(0.0, f64::max);
        let max = (max > 0.0).then_some((max / 1000.0) as f32);
        let c = Cat::Cpu;
        m.add("cpu.usage", "Overall utilization", &model, c, Unit::Percent, Some(100.0));
        for i in 0..threads {
            m.add(&format!("cpu.t{i}"), &format!("Thread {i} utilization"), &model, c, Unit::Percent, Some(100.0));
        }
        for i in 0..cores {
            m.add(&format!("cpu.c{i}"), &format!("Core {i} utilization"), &model, c, Unit::Percent, Some(100.0));
        }
        let no_freq = "The CPU driver does not report clock speeds";
        if num("/sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq").is_some() {
            m.add("cpu.freq", "Clock speed (average)", &model, c, Unit::MHz, max);
            m.add("cpu.freqmax", "Clock speed (fastest core)", &model, c, Unit::MHz, max);
        } else {
            m.missing("cpu.freq", "Clock speed (average)", &model, c, Unit::MHz, no_freq);
        }
        let temp = sensors::find(&["k10temp", "zenpower", "coretemp", "cpu_thermal"], &["Tctl", "Tdie", "Package id 0", ""]);
        if temp.is_some() {
            m.add("cpu.temp", "Temperature", &model, c, Unit::Celsius, Some(100.0));
        } else {
            m.missing("cpu.temp", "Temperature", &model, c, Unit::Celsius, "No CPU temperature sensor driver is loaded");
        }
        let rapl = "/sys/class/powercap/intel-rapl:0/energy_uj";
        let rapl_ok = num(rapl).is_some();
        if rapl_ok {
            m.add("cpu.power", "Package power", &model, c, Unit::Watts, None);
        } else {
            let why = if Path::new(rapl).exists() {
                "Linux only lets administrators read CPU power on this system"
            } else {
                "The CPU does not expose a power counter"
            };
            m.missing("cpu.power", "Package power", &model, c, Unit::Watts, why);
        }
        for (id, n) in [("cpu.load1", "Load average, 1 minute"), ("cpu.load5", "Load average, 5 minutes"), ("cpu.load15", "Load average, 15 minutes")] {
            m.add(id, n, &model, c, Unit::Load, None);
        }
        m.add("cpu.cores", "Core count", &model, c, Unit::Count, None);
        m.add("cpu.threads", "Thread count", &model, c, Unit::Count, None);
        m.set("cpu.cores", Some(cores as f64));
        m.set("cpu.threads", Some(threads as f64));
        Cpu { last: vec![], threads, cores, model, temp, rapl: rapl_ok.then(|| rapl.into()), energy: Counter::default() }
    }

    pub fn sample(&mut self, m: &mut Metrics, dt: f64) {
        let now = parse(&read("/proc/stat").unwrap_or_default());
        if self.last.len() == now.len() && !now.is_empty() {
            let pct: Vec<f64> = self.last.iter().zip(&now).map(|(a, b)| percent(*a, *b)).collect();
            m.set("cpu.usage", Some(pct[0]));
            let mut cores: std::collections::BTreeMap<(i64, i64), Vec<f64>> = Default::default();
            for (i, p) in pct[1..].iter().enumerate() {
                m.set(&format!("cpu.t{i}"), Some(*p));
                cores.entry(self.core_of(i)).or_default().push(*p);
            }
            for (i, v) in cores.values().enumerate() {
                m.set(&format!("cpu.c{i}"), Some(v.iter().sum::<f64>() / v.len() as f64));
            }
        }
        self.last = now;
        let f: Vec<f64> = (0..self.threads)
            .filter_map(|i| num(format!("/sys/devices/system/cpu/cpu{i}/cpufreq/scaling_cur_freq")))
            .collect();
        if !f.is_empty() {
            m.set("cpu.freq", Some(f.iter().sum::<f64>() / f.len() as f64 / 1000.0));
            m.set("cpu.freqmax", Some(f.iter().cloned().fold(0.0, f64::max) / 1000.0));
        }
        if let Some(t) = &self.temp {
            m.set("cpu.temp", num(t).map(|v| v / 1000.0));
        }
        if let Some(e) = self.rapl.as_ref().and_then(num) {
            m.set("cpu.power", self.energy.rate(e, dt).map(|uj| uj / 1e6));
        }
        if let Some(l) = read("/proc/loadavg") {
            for (id, v) in ["cpu.load1", "cpu.load5", "cpu.load15"].iter().zip(l.split(' ')) {
                m.set(id, v.parse().ok());
            }
        }
    }

    fn core_of(&self, cpu: usize) -> (i64, i64) {
        // Topology never changes while running, so remember it.
        static MAP: std::sync::OnceLock<Vec<(i64, i64)>> = std::sync::OnceLock::new();
        let map = MAP.get_or_init(|| {
            (0..self.threads)
                .map(|i| {
                    let t = format!("/sys/devices/system/cpu/cpu{i}/topology");
                    let g = |n: &str| num(format!("{t}/{n}")).map_or(-1, |v| v as i64);
                    (g("physical_package_id"), g("core_id"))
                })
                .collect()
        });
        map.get(cpu).copied().unwrap_or((-1, cpu as i64))
    }
}

fn parse(stat: &str) -> Vec<(u64, u64)> {
    stat.lines().take_while(|l| l.starts_with("cpu")).filter_map(parse_line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stat_lines_and_percent() {
        let s = "cpu  100 0 100 700 100 0 0 0 50 0\ncpu0 1 0 1 8 0 0 0 0 0 0\nintr 5\n";
        let v = parse(s);
        assert_eq!(v, vec![(200, 1000), (2, 10)], "iowait is idle; guest time is already in user");
        assert_eq!(percent((200, 1000), (250, 1100)), 50.0);
        assert_eq!(percent((200, 1000), (200, 1000)), 0.0);
    }
}
