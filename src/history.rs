//! Optional recording to disk: one line of JSON every ten seconds, one file per day, local only.
use crate::fmt;
use crate::store::Store;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

pub const STEP: f64 = 10.0;

#[derive(Serialize, Deserialize)]
struct Line {
    t: f64,
    m: BTreeMap<String, f32>,
    /// name, CPU %, memory bytes, GPU %
    a: Vec<(String, f32, f64, f32)>,
}

pub fn dir() -> PathBuf {
    crate::os::data_home().join("umbrella-monitor/history")
}

pub struct Recorder {
    dir: PathBuf,
    last: f64,
}

/// Metrics worth keeping for days.
fn wanted(id: &str) -> bool {
    matches!(id, "cpu.usage" | "cpu.temp" | "cpu.power" | "cpu.freq" | "mem.usage" | "mem.swap" | "net.down" | "net.up")
        || (id.starts_with("gpu") && [".usage", ".vram", ".temp", ".hotspot", ".power"].iter().any(|s| id.ends_with(s)))
        || (id.starts_with("disk.") && [".util", ".read", ".write", ".temp"].iter().any(|s| id.ends_with(s)))
        || (id.starts_with("fs.") && id.ends_with(".used"))
}

impl Recorder {
    pub fn new(dir: PathBuf) -> Self {
        Recorder { dir, last: 0.0 }
    }

    pub fn due(&self, t: f64) -> bool {
        (t - self.last).abs() >= STEP
    }

    pub fn write(&mut self, s: &Store, apps: Vec<(String, f32, f64, f32)>, days: u32) -> std::io::Result<()> {
        let t = s.last_time();
        let new_day = fmt::date(t) != fmt::date(self.last);
        self.last = t;
        let m = s
            .infos()
            .iter()
            .filter(|i| wanted(&i.id))
            .filter_map(|i| Some((i.id.clone(), (s.stats(&i.id, STEP)?.0 * 100.0).round() / 100.0)))
            .collect();
        std::fs::create_dir_all(&self.dir)?;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join(format!("{}.jsonl", fmt::date(t))))?;
        // One write call per line, so a crash can only cut off the last one.
        let mut l = serde_json::to_vec(&Line { t: t.round(), m, a: apps })?;
        l.push(b'\n');
        f.write_all(&l)?;
        if new_day {
            self.expire(t - days as f64 * 86400.0);
        }
        Ok(())
    }

    /// Delete our own day files older than the limit.
    pub fn expire(&self, before: f64) {
        let limit = format!("{}.jsonl", fmt::date(before));
        for f in days(&self.dir) {
            if f < limit {
                let _ = std::fs::remove_file(self.dir.join(f));
            }
        }
    }
}

fn days(dir: &Path) -> Vec<String> {
    let day = |f: &String| f.len() == 16 && f.ends_with(".jsonl") && f.bytes().take(10).enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() });
    crate::sys::ls(dir).into_iter().filter(day).collect()
}

pub fn clear(dir: &Path) {
    for f in days(dir) {
        let _ = std::fs::remove_file(dir.join(f));
    }
}

pub fn size(dir: &Path) -> u64 {
    days(dir).iter().filter_map(|f| std::fs::metadata(dir.join(f)).ok()).map(|m| m.len()).sum()
}

#[derive(Default, Clone)]
pub struct AppUse {
    pub name: String,
    pub cpu: f64,
    pub cpu_max: f32,
    pub mem: f64,
    pub mem_max: f64,
    pub gpu: f64,
    /// Seconds it was among the busiest apps.
    pub secs: f64,
}

#[derive(Default)]
pub struct History {
    pub times: Vec<f64>,
    pub series: HashMap<String, Vec<f32>>,
    pub apps: Vec<AppUse>,
}

pub fn load(dir: &Path, from: f64, to: f64) -> History {
    let mut h = History::default();
    let mut apps: HashMap<String, AppUse> = HashMap::new();
    let (a, b) = (format!("{}.jsonl", fmt::date(from)), format!("{}.jsonl", fmt::date(to)));
    for f in days(dir).into_iter().filter(|f| *f >= a && *f <= b) {
        let Ok(f) = std::fs::File::open(dir.join(f)) else { continue };
        for l in std::io::BufReader::new(f).lines().map_while(Result::ok) {
            // A damaged line (power loss) is skipped, the rest is still good.
            let Ok(l) = serde_json::from_str::<Line>(&l) else { continue };
            if l.t < from || l.t > to {
                continue;
            }
            let n = h.times.len();
            h.times.push(l.t);
            for (k, v) in l.m {
                let s = h.series.entry(k).or_default();
                s.resize(n, f32::NAN);
                s.push(v);
            }
            for (name, cpu, mem, gpu) in l.a {
                let e = apps.entry(name.clone()).or_insert_with(|| AppUse { name, ..Default::default() });
                e.cpu += cpu as f64;
                e.cpu_max = e.cpu_max.max(cpu);
                e.mem += mem;
                e.mem_max = e.mem_max.max(mem);
                e.gpu += gpu as f64;
                e.secs += STEP;
            }
        }
    }
    let n = h.times.len();
    h.series.values_mut().for_each(|s| s.resize(n, f32::NAN));
    h.apps = apps.into_values().collect();
    for a in &mut h.apps {
        let k = a.secs / STEP;
        a.cpu /= k;
        a.mem /= k;
        a.gpu /= k;
    }
    h.apps.sort_by(|a, b| (b.cpu * b.secs).total_cmp(&(a.cpu * a.secs)));
    h
}

impl History {
    /// (average, peak)
    pub fn stats(&self, id: &str) -> Option<(f32, f32)> {
        let v: Vec<f32> = self.series.get(id)?.iter().copied().filter(|v| !v.is_nan()).collect();
        (!v.is_empty()).then(|| (v.iter().sum::<f32>() / v.len() as f32, v.iter().cloned().fold(f32::MIN, f32::max)))
    }

    /// Points scaled to a graph of width `w`, with a break wherever recording was off.
    pub fn points(&self, id: &str, from: f64, to: f64, w: f32) -> Vec<(f32, f32)> {
        let Some(s) = self.series.get(id) else { return vec![] };
        let mut out = vec![];
        let mut last = f64::MIN;
        for (t, v) in self.times.iter().zip(s) {
            let x = ((t - from) / (to - from)) as f32 * w;
            if t - last > STEP * 3.0 {
                out.push((x, f32::NAN));
            }
            last = *t;
            out.push((x, *v));
        }
        crate::store::thin(out.into_iter(), w)
    }

    pub fn csv(&self) -> String {
        let mut keys: Vec<&String> = self.series.keys().collect();
        keys.sort();
        let quote = |s: &str| if s.contains([',', '"']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() };
        let mut o = format!("time{}\n", keys.iter().map(|k| format!(",{}", quote(k))).collect::<String>());
        for (i, t) in self.times.iter().enumerate() {
            o.push_str(&fmt::datetime(*t));
            for k in &keys {
                let v = self.series[*k][i];
                o.push_str(&if v.is_nan() { ",".into() } else { format!(",{v}") });
            }
            o.push('\n');
        }
        o
    }

    pub fn json(&self) -> String {
        let rows: Vec<_> = self
            .times
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let m: BTreeMap<_, _> = self.series.iter().filter(|(_, v)| !v[i].is_nan()).map(|(k, v)| (k, v[i])).collect();
                serde_json::json!({ "time": t, "metrics": m })
            })
            .collect();
        let apps: Vec<_> = self.apps.iter().map(|a| serde_json::json!({ "name": a.name, "average_cpu_percent": a.cpu, "peak_cpu_percent": a.cpu_max, "average_memory_bytes": a.mem, "peak_memory_bytes": a.mem_max, "average_gpu_percent": a.gpu, "seconds": a.secs })).collect();
        serde_json::to_string_pretty(&serde_json::json!({ "samples": rows, "applications": apps })).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::{Cat, Metrics, Unit};
    #[test]
    fn record_load_export_expire() {
        let d = std::env::temp_dir().join(format!("um-hist-{}", std::process::id()));
        let mut m = Metrics::default();
        m.add("cpu.usage", "", "", Cat::Cpu, Unit::Percent, None);
        m.add("fs./a,b.used", "", "", Cat::Storage, Unit::Percent, None);
        let mut s = Store::new(60.0);
        let mut r = Recorder::new(d.clone());
        let t0 = 1_800_000_000.0;
        for i in 0..4 {
            let t = t0 + i as f64 * STEP;
            m.set("cpu.usage", Some(i as f64 * 10.0));
            m.set("fs./a,b.used", Some(5.0));
            s.push(t, &m.infos.clone(), &m.values);
            assert!(r.due(t));
            r.write(&s, vec![("App".into(), 2.0 * i as f32, 100.0, 0.0)], 7).unwrap();
        }
        let day = std::fs::read_dir(&d).unwrap().next().unwrap().unwrap().path();
        std::fs::OpenOptions::new().append(true).open(&day).unwrap().write_all(b"{\"t\":12").unwrap();
        let h = load(&d, t0, t0 + 100.0);
        assert_eq!(h.times.len(), 4, "the damaged line is skipped");
        assert_eq!(h.stats("fs./a,b.used"), Some((5.0, 5.0)));
        assert_eq!((h.apps[0].cpu, h.apps[0].cpu_max), (3.0, 6.0));
        assert!(h.csv().starts_with("time,cpu.usage,\"fs./a,b.used\"\n"));
        assert!(serde_json::from_str::<serde_json::Value>(&h.json()).is_ok());
        std::fs::write(d.join("notes.txt"), "mine").unwrap();
        r.expire(t0 + 9e6);
        assert_eq!(crate::sys::ls(&d), ["notes.txt"], "only our own day files are deleted");
        std::fs::remove_dir_all(d).unwrap();
    }
}
