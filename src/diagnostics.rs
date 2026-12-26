//! Findings drawn only from what was measured, each with its evidence.
use crate::fmt;
use crate::store::Store;
use crate::sys::Cat;
use std::collections::{HashMap, VecDeque};

#[derive(Clone, PartialEq, Debug)]
pub struct Finding {
    /// 0 all fine, 1 worth knowing, 2 needs attention.
    pub level: i32,
    pub title: String,
    pub evidence: String,
}

/// Memory of each application every 30 seconds, for up to 30 minutes.
#[derive(Default)]
pub struct MemTrack {
    last: f64,
    apps: HashMap<String, (String, VecDeque<f64>)>,
}

pub const EVERY: f64 = 30.0;

impl MemTrack {
    pub fn feed(&mut self, t: f64, apps: impl Iterator<Item = (String, String, f64)>) {
        if t - self.last < EVERY {
            return;
        }
        self.last = t;
        let mut seen = std::collections::HashSet::new();
        for (key, name, mem) in apps {
            let e = self.apps.entry(key.clone()).or_insert((name, VecDeque::new()));
            e.1.push_back(mem);
            if e.1.len() > 60 {
                e.1.pop_front();
            }
            seen.insert(key);
        }
        self.apps.retain(|k, _| seen.contains(k));
    }

    fn growing(&self) -> Vec<Finding> {
        let mut v = vec![];
        for (name, m) in self.apps.values() {
            // Ten minutes at least: programs that just started always grow.
            if m.len() < 20 {
                continue;
            }
            let part = m.len() / 5;
            let avg: Vec<f64> = (0..5).map(|i| m.iter().skip(m.len() - part * (5 - i)).take(part).sum::<f64>() / part as f64).collect();
            let (a, b) = (avg[0], avg[4]);
            if avg.windows(2).all(|w| w[1] > w[0]) && b - a > (a * 0.3).max(200e6) {
                v.push(Finding {
                    level: 1,
                    title: format!("{name} keeps using more memory"),
                    evidence: format!(
                        "It grew from {} to {} over the last {}, without dropping in between. This can be normal while it loads data; if it never stops, restarting it frees the memory.",
                        fmt::bytes(a), fmt::bytes(b), fmt::span((m.len() as f64 * EVERY / 60.0) as u32 * 60)
                    ),
                });
            }
        }
        v.sort_by(|a, b| a.title.cmp(&b.title));
        v
    }
}

/// `top` names the application using most CPU, memory and GPU right now.
pub fn run(s: &Store, mem: &MemTrack, top: &[String; 3]) -> Vec<Finding> {
    let mut v = vec![];
    // Sustained means measured over at least two minutes.
    let long = |id: &str| s.stats(id, 300.0).filter(|x| x.2 >= 120.0);
    let over = |t: f64| fmt::span((t / 60.0).round().max(1.0) as u32 * 60);
    let mut add = |level, title: String, evidence: String| v.push(Finding { level, title, evidence });
    let who = |n: &String, what: &str| if n.is_empty() { String::new() } else { format!(" {n} is using the most {what} right now.") };

    if let Some((a, m, t)) = long("cpu.usage").filter(|x| x.0 >= 85.0) {
        add(2, "The processor has been very busy".into(), format!("It averaged {a:.0}% and peaked at {m:.0}% over the last {}.{}", over(t), who(&top[0], "processor time")));
    }
    if let (Some(p), Some(a)) = (s.latest("mem.usage"), s.latest("mem.available")) {
        if p >= 90.0 {
            add(2, "Memory is almost full".into(), format!("{p:.0}% is in use and {} is available.{}", fmt::bytes(a as f64), who(&top[1], "memory")));
        }
    }
    if let Some((a, _, t)) = long("mem.pressure").filter(|x| x.0 >= 10.0) {
        add(2, "Programs are waiting for memory".into(), format!("Linux reports that at least one program was stalled for {a:.0}% of the last {}.", over(t)));
    }
    if let Some(sw) = s.latest("mem.swap").filter(|v| *v >= 60.0) {
        let stall = s.stats("mem.pressure", 300.0).map_or(0.0, |x| x.0);
        let note = if stall < 1.0 { " Programs are hardly waiting for memory, so this is probably old, unused data and not slowing anything down." } else { " Programs are also waiting for memory, so this may slow the system." };
        add(if stall < 1.0 { 0 } else { 2 }, "Much of the swap space is in use".into(), format!("{sw:.0}% is used ({}).{note}", s.text("mem.swapused")));
    }
    for i in s.infos() {
        if i.missing.is_some() {
            continue;
        }
        if i.id.starts_with("disk.") && i.id.ends_with(".util") {
            if let Some((a, _, t)) = long(&i.id).filter(|x| x.0 >= 80.0) {
                let l = s.stats(&i.id.replace(".util", ".latency"), 300.0).map_or(0.0, |x| x.0);
                add(2, format!("{} has been busy", i.device), format!("It was active {a:.0}% of the last {}, with an average response time of {l:.1} ms.", over(t)));
            }
        }
        if i.id.starts_with("disk.") && i.id.ends_with(".smart") && s.latest(&i.id) == Some(0.0) {
            add(2, format!("{} reports a problem", i.device), "The drive's own SMART self-check raised a warning. Back up important files and look at the details with a disk tool.".into());
        }
        if i.id.starts_with("fs.") && i.id.ends_with(".used") {
            if let Some(u) = s.latest(&i.id).filter(|u| *u >= 90.0) {
                add(if u >= 95.0 { 2 } else { 1 }, format!("{} is almost full", i.device), format!("{u:.0}% is used and {} is free.", s.text(&i.id.replace(".used", ".free"))));
            }
        }
        if i.cat == Cat::Gpu && i.id.ends_with(".temp") {
            if let Some((a, m, t)) = long(&i.id).filter(|x| x.0 >= 85.0) {
                add(2, format!("{} is unusually warm", i.device), format!("It averaged {} and reached {} over the last {}.{}", fmt::plain(a, i.unit), fmt::plain(m, i.unit), over(t), who(&top[2], "graphics power")));
            }
        }
    }
    // Hot, fully loaded and clocked well below what it reached earlier: signs of throttling, not proof.
    let (hot, now, best) = (s.stats("cpu.temp", 30.0), s.stats("cpu.freqmax", 30.0), s.stats("cpu.freqmax", 1e9));
    if let (Some(h), Some(n), Some(b), Some(u)) = (hot, now, best, s.stats("cpu.usage", 30.0)) {
        if h.0 >= 88.0 && u.0 >= 50.0 && n.0 < b.1 * 0.8 {
            add(2, "The processor may be slowing down because of heat".into(), format!("At {} its fastest core runs at {}, while it reached {} earlier. Heat is a likely cause, though a power limit looks the same.", fmt::plain(h.0, crate::sys::Unit::Celsius), fmt::freq(n.0 as f64), fmt::freq(b.1 as f64)));
        }
    }
    v.extend(mem.growing());
    v.sort_by_key(|f| -f.level);
    if !v.iter().any(|f| f.level > 0) {
        let t = s.stats("cpu.usage", 300.0).map_or(0.0, |x| x.2);
        v.insert(0, Finding { level: 0, title: "No problems found".into(), evidence: if t < 120.0 { "Checks that need a longer look start after two minutes of monitoring.".into() } else { format!("Based on measurements from the last {}.", over(t)) } });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::{Metrics, Unit};
    #[test]
    fn needs_time_and_evidence() {
        let mut m = Metrics::default();
        m.add("cpu.usage", "", "", Cat::Cpu, Unit::Percent, Some(100.0));
        let mut s = Store::new(600.0);
        let go = |s: &mut Store, m: &mut Metrics, a: i32, b: i32| {
            for t in a..b {
                m.set("cpu.usage", Some(97.0));
                s.push(t as f64, &m.infos.clone(), &m.values);
            }
        };
        let top = [String::from("Blender"), String::new(), String::new()];
        go(&mut s, &mut m, 0, 60);
        assert_eq!(run(&s, &MemTrack::default(), &top)[0].level, 0, "one minute is not sustained");
        go(&mut s, &mut m, 60, 200);
        let f = &run(&s, &MemTrack::default(), &top)[0];
        assert!(f.level == 2 && f.evidence.contains("97%") && f.evidence.contains("Blender"), "{f:?}");
    }
    #[test]
    fn growth_is_steady_not_a_jump_back_and_forth() {
        let (mut up, mut wave) = (MemTrack::default(), MemTrack::default());
        for i in 1..=30 {
            let t = i as f64 * EVERY;
            up.feed(t, std::iter::once(("a".into(), "A".into(), 500e6 + i as f64 * 20e6)));
            wave.feed(t, std::iter::once(("a".into(), "A".into(), 500e6 + (i % 7) as f64 * 100e6)));
        }
        assert_eq!(up.growing().len(), 1);
        assert_eq!(wave.growing().len(), 0);
    }
}
