//! Rolling history of every metric, and the graph shapes drawn from it.
use crate::fmt;
use crate::sys::{Info, Unit};
use std::collections::{HashMap, VecDeque};
use std::fmt::Write;
use std::sync::Arc;

#[derive(Default)]
pub struct Store {
    infos: Arc<Vec<Info>>,
    index: HashMap<String, usize>,
    times: VecDeque<f64>,
    /// One ring per metric, aligned with the end of `times`.
    data: Vec<VecDeque<f32>>,
    pub keep: f64,
    pub system_disk: String,
}

impl Store {
    #[cfg(test)]
    pub fn new(keep: f64) -> Self {
        Store { keep, ..Default::default() }
    }

    pub fn push(&mut self, time: f64, infos: &Arc<Vec<Info>>, values: &[f32]) {
        if !Arc::ptr_eq(&self.infos, infos) {
            for (i, x) in infos.iter().enumerate().skip(self.data.len()) {
                self.index.insert(x.id.clone(), i);
                self.data.push(VecDeque::new());
            }
            self.infos = infos.clone();
        }
        // The clock was set back; old times would otherwise sit in the future.
        if self.times.back().is_some_and(|t| *t > time) {
            self.times.clear();
            self.data.iter_mut().for_each(VecDeque::clear);
        }
        self.times.push_back(time);
        for (d, v) in self.data.iter_mut().zip(values) {
            d.push_back(*v);
        }
        let old = self.times.iter().take_while(|t| **t < time - self.keep).count();
        self.times.drain(..old);
        let n = self.times.len();
        for d in &mut self.data {
            let cut = d.len().saturating_sub(n);
            d.drain(..cut);
        }
    }

    pub fn infos(&self) -> &[Info] {
        &self.infos
    }

    /// "disk.sys.x" stands for the drive the system is on, so layouts work on every machine.
    pub fn resolve(&self, id: &str) -> String {
        match id.strip_prefix("disk.sys.") {
            Some(k) => format!("disk.{}.{k}", self.system_disk),
            None => id.into(),
        }
    }

    fn at(&self, id: &str) -> Option<usize> {
        self.index.get(id).or_else(|| self.index.get(&self.resolve(id))).copied()
    }

    pub fn info(&self, id: &str) -> Option<&Info> {
        self.at(id).map(|i| &self.infos[i])
    }

    pub fn latest(&self, id: &str) -> Option<f32> {
        self.data[self.at(id)?].back().copied().filter(|v| !v.is_nan())
    }

    pub fn unit(&self, id: &str) -> Unit {
        self.info(id).map_or(Unit::Count, |i| i.unit)
    }

    pub fn text(&self, id: &str) -> String {
        match self.info(id) {
            Some(i) => fmt::plain(self.latest(id).unwrap_or(f32::NAN), i.unit),
            None => "N/A".into(),
        }
    }

    pub fn last_time(&self) -> f64 {
        self.times.back().copied().unwrap_or(0.0)
    }

    /// (time, value) pairs of the last `secs` seconds; missing readings are NaN.
    pub fn range(&self, id: &str, secs: f64) -> impl DoubleEndedIterator<Item = (f64, f32)> + '_ {
        let from = self.last_time() - secs;
        let d = self.at(id).map(|i| &self.data[i]);
        let len = d.map_or(0, |d| d.len());
        let skip = self.times.len() - len;
        let start = self.times.partition_point(|t| *t < from).max(skip);
        (start..skip + len).map(move |i| (self.times[i], d.unwrap()[i - skip]))
    }

    /// Average, highest value and seconds covered.
    pub fn stats(&self, id: &str, secs: f64) -> Option<(f32, f32, f64)> {
        let (mut sum, mut n, mut max, mut first) = (0.0f64, 0, f32::MIN, None);
        for (t, v) in self.range(id, secs).filter(|x| !x.1.is_nan()) {
            first.get_or_insert(t);
            sum += v as f64;
            n += 1;
            max = max.max(v);
        }
        (n > 0).then(|| ((sum / n as f64) as f32, max, self.last_time() - first.unwrap()))
    }

    /// Upper end of a graph showing these metrics together.
    pub fn scale(&self, ids: &[String], secs: f64) -> f32 {
        let unit = ids.first().map_or(Unit::Count, |i| self.unit(i));
        if matches!(unit, Unit::Percent | Unit::Celsius | Unit::Bytes | Unit::Health) {
            if let Some(m) = ids.first().and_then(|i| self.info(i)).and_then(|i| i.max) {
                return m;
            }
        }
        let top = ids.iter().filter_map(|i| self.stats(i, secs)).map(|s| s.1).fold(0.0, f32::max);
        fmt::nice_max(top, unit)
    }

    pub fn points(&self, id: &str, secs: f64, w: f32) -> Vec<(f32, f32)> {
        let end = self.last_time();
        thin(self.range(id, secs).map(|(t, v)| (((t - end + secs) / secs) as f32 * w, v)), w)
    }

    /// The reading closest to `frac` (0 to 1) across a graph of `secs` seconds.
    pub fn sample_at(&self, id: &str, secs: f64, frac: f64) -> Option<(f64, f32)> {
        let t = self.last_time() - secs * (1.0 - frac);
        let near = self.range(id, secs).filter(|p| !p.1.is_nan()).min_by(|a, b| (a.0 - t).abs().total_cmp(&(b.0 - t).abs()))?;
        // Pointing at a stretch from before the program started shows nothing.
        ((near.0 - t).abs() < (secs / 20.0).max(3.0)).then_some(near)
    }
}

/// At most one point every two pixels, keeping the highest so short spikes stay visible.
pub fn thin(it: impl Iterator<Item = (f32, f32)>, w: f32) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = vec![];
    let mut cell = i32::MIN;
    for (x, v) in it {
        let c = (x / 2.0).floor() as i32;
        match out.last_mut() {
            Some(l) if c == cell && !l.1.is_nan() && !v.is_nan() => l.1 = l.1.max(v),
            _ => out.push((x, v)),
        }
        cell = c;
    }
    let _ = w;
    out
}

/// SVG path through the points. `fill` closes each stretch down to the baseline.
pub fn path(pts: &[(f32, f32)], h: f32, min: f32, max: f32, fill: bool) -> String {
    let span = (max - min).max(f32::EPSILON);
    let y = |v: f32| (h - ((v - min) / span).clamp(0.0, 1.0) * h).clamp(0.5, (h - 0.5).max(0.5));
    let mut s = String::with_capacity(pts.len() * 14);
    for run in pts.split(|p| p.1.is_nan()).filter(|r| !r.is_empty()) {
        if fill {
            let _ = write!(s, "M{:.1} {h:.1}", run[0].0);
        }
        for (i, p) in run.iter().enumerate() {
            let _ = write!(s, "{}{:.1} {:.1}", if i == 0 && !fill { 'M' } else { 'L' }, p.0, y(p.1));
        }
        if fill {
            let _ = write!(s, "L{:.1} {h:.1}Z", run[run.len() - 1].0);
        }
    }
    s
}

pub fn bars(pts: &[(f32, f32)], w: f32, h: f32, min: f32, max: f32) -> String {
    let n = ((w / 7.0) as usize).max(1);
    let step = w / n as f32;
    let mut top = vec![f32::NAN; n];
    for (x, v) in pts.iter().filter(|p| !p.1.is_nan()) {
        let i = ((x / step) as usize).min(n - 1);
        top[i] = top[i].max(*v);
    }
    let mut s = String::new();
    for (i, v) in top.iter().enumerate().filter(|(_, v)| !v.is_nan()) {
        let bh = ((v - min) / (max - min).max(f32::EPSILON)).clamp(0.0, 1.0) * h;
        let (x, y) = (i as f32 * step, h - bh.max(1.0));
        let _ = write!(s, "M{x:.1} {y:.1}H{:.1}V{h:.1}H{x:.1}Z", x + step - 2.0);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::{Cat, Metrics};
    #[test]
    fn rolling_window_and_late_metrics() {
        let mut m = Metrics::default();
        m.add("a", "A", "", Cat::Cpu, Unit::Percent, Some(100.0));
        let mut s = Store { keep: 10.0, ..Default::default() };
        for t in 0..20 {
            if t == 15 {
                m.add("b", "B", "", Cat::Cpu, Unit::Percent, None);
            }
            m.set("a", Some(t as f64));
            m.set("b", Some(1.0));
            s.push(t as f64, &m.infos.clone(), &m.values);
        }
        let a: Vec<_> = s.range("a", 3.0).collect();
        assert_eq!(a, vec![(16.0, 16.0), (17.0, 17.0), (18.0, 18.0), (19.0, 19.0)]);
        assert_eq!(s.range("a", 99.0).count(), 11);
        let b: Vec<_> = s.range("b", 99.0).collect();
        assert_eq!((b.len(), b[0].0), (5, 15.0), "a metric that appeared later lines up with its own times");
        assert_eq!(s.stats("a", 3.0), Some((17.5, 19.0, 3.0)));
        assert_eq!(s.sample_at("a", 3.0, 0.34).unwrap().0, 17.0);
    }
    #[test]
    fn gaps_split_the_line() {
        let p = path(&[(0.0, 0.0), (5.0, 100.0), (6.0, f32::NAN), (10.0, 50.0)], 11.0, 0.0, 100.0, false);
        assert_eq!(p, "M0.0 10.5L5.0 0.5M10.0 5.5");
    }
}
