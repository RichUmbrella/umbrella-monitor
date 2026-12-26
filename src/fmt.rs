//! Turning raw values into text, following the user's unit choices.
use crate::sys::Unit;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub static FAHRENHEIT: AtomicBool = AtomicBool::new(false);
pub static NET_BYTES: AtomicBool = AtomicBool::new(false);

fn scaled(v: f64, step: f64, units: &[&str]) -> (f64, usize) {
    let (mut v, mut i) = (v, 0);
    while v.abs() >= step * 0.9995 && i + 1 < units.len() {
        v /= step;
        i += 1;
    }
    (v, i)
}

fn sig(v: f64) -> String {
    // Adding zero turns -0.0 into 0.0.
    let v = v + 0.0;
    if v == 0.0 || v.abs() >= 99.95 { format!("{v:.0}") } else { format!("{v:.1}") }
}

pub fn bytes(v: f64) -> String {
    let u = ["B", "KB", "MB", "GB", "TB", "PB"];
    let (x, i) = scaled(v, 1024.0, &u);
    if i == 0 { format!("{:.0} B", x + 0.0) } else { format!("{} {}", sig(x), u[i]) }
}

pub fn freq(mhz: f64) -> String {
    if mhz >= 1000.0 { format!("{:.2} GHz", mhz / 1000.0) } else { format!("{mhz:.0} MHz") }
}

pub fn net(v: f64) -> String {
    if NET_BYTES.load(Relaxed) {
        return format!("{}/s", bytes(v));
    }
    let u = ["bps", "Kbps", "Mbps", "Gbps"];
    let (x, i) = scaled(v * 8.0, 1000.0, &u);
    if i == 0 { format!("{:.0} bps", x + 0.0) } else { format!("{} {}", sig(x), u[i]) }
}

pub fn duration(s: f64) -> String {
    let s = s.max(0.0) as u64;
    let (d, h, m, s) = (s / 86400, s / 3600 % 24, s / 60 % 60, s % 60);
    if d > 0 { format!("{d}d {h:02}:{m:02}:{s:02}") } else { format!("{h}:{m:02}:{s:02}") }
}

/// "30 seconds", "5 minutes", "1 hour"
pub fn span(s: u32) -> String {
    let (n, u) = match s {
        s if s >= 3600 && s % 3600 == 0 => (s / 3600, "hour"),
        s if s >= 60 && s % 60 == 0 => (s / 60, "minute"),
        s => (s, "second"),
    };
    format!("{n} {u}{}", if n == 1 { "" } else { "s" })
}

pub fn plain(v: f32, unit: Unit) -> String {
    if v.is_nan() {
        return "N/A".into();
    }
    let v = v as f64 + 0.0;
    match unit {
        Unit::Percent => format!("{v:.0}%"),
        Unit::Celsius if FAHRENHEIT.load(Relaxed) => format!("{:.0}°F", v * 1.8 + 32.0),
        Unit::Celsius => format!("{v:.0}°C"),
        Unit::MHz => freq(v),
        Unit::Watts => format!("{} W", sig(v)),
        Unit::Bytes => bytes(v),
        Unit::Rate => format!("{}/s", bytes(v)),
        Unit::NetRate => net(v),
        Unit::Count => format!("{v:.0}"),
        Unit::Ms => format!("{} ms", if v < 10.0 { format!("{v:.1}") } else { format!("{v:.0}") }),
        Unit::Seconds => duration(v),
        Unit::Rpm => format!("{v:.0} RPM"),
        Unit::Load => format!("{v:.2}"),
        Unit::Health => if v > 0.0 { "Passed" } else { "Warning" }.into(),
    }
}

/// Factor and offset between a raw value and the unit people type in, plus its name.
fn entry(unit: Unit) -> (f64, f64, &'static str) {
    match unit {
        Unit::Percent => (1.0, 0.0, "%"),
        Unit::Celsius if FAHRENHEIT.load(Relaxed) => (1.8, 32.0, "°F"),
        Unit::Celsius => (1.0, 0.0, "°C"),
        Unit::MHz => (1.0, 0.0, "MHz"),
        Unit::Watts => (1.0, 0.0, "W"),
        Unit::Bytes => (1.0 / 1073741824.0, 0.0, "GB"),
        Unit::Rate => (1.0 / 1048576.0, 0.0, "MB/s"),
        Unit::NetRate if NET_BYTES.load(Relaxed) => (1.0 / 1048576.0, 0.0, "MB/s"),
        Unit::NetRate => (8e-6, 0.0, "Mbps"),
        Unit::Ms => (1.0, 0.0, "ms"),
        Unit::Seconds => (1.0, 0.0, "s"),
        Unit::Rpm => (1.0, 0.0, "RPM"),
        Unit::Count | Unit::Load | Unit::Health => (1.0, 0.0, ""),
    }
}

pub fn entry_unit(u: Unit) -> &'static str {
    entry(u).2
}

pub fn to_entry(v: f32, u: Unit) -> String {
    let (f, o, _) = entry(u);
    let s = format!("{:.2}", v as f64 * f + o);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub fn from_entry(s: &str, u: Unit) -> Option<f32> {
    let (f, o, _) = entry(u);
    let v: f64 = s.trim().replace(',', ".").parse().ok()?;
    v.is_finite().then(|| ((v - o) / f) as f32)
}

/// A round upper limit for a graph whose highest value is `v`.
pub fn nice_max(v: f32, unit: Unit) -> f32 {
    let steps = |x: f64, base: f64| {
        let p = base.powf(x.log(base).floor());
        [1.0, 2.0, 4.0, 5.0, 8.0, 10.0, 20.0, 40.0, 50.0, 100.0, 200.0, 400.0, 500.0, 1000.0, 1024.0].iter().map(|s| s * p).find(|s| *s >= x * 0.999).unwrap_or(x)
    };
    let v = v as f64;
    let r = match unit {
        Unit::Bytes | Unit::Rate => steps(v.max(1048576.0), 1024.0),
        Unit::NetRate if NET_BYTES.load(Relaxed) => steps(v.max(131072.0), 1024.0),
        Unit::NetRate => steps((v * 8.0).max(1e6), 1000.0) / 8.0,
        _ => steps(v.max(1.0), 10.0),
    };
    r as f32
}

fn local(t: f64) -> libc::tm {
    // SAFETY: localtime_r writes only into the struct handed to it.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        let t = t as libc::time_t;
        libc::localtime_r(&t, &mut tm);
        tm
    }
}

pub fn clock(t: f64) -> String {
    let t = local(t);
    format!("{:02}:{:02}:{:02}", t.tm_hour, t.tm_min, t.tm_sec)
}

pub fn date(t: f64) -> String {
    let t = local(t);
    format!("{:04}-{:02}-{:02}", t.tm_year + 1900, t.tm_mon + 1, t.tm_mday)
}

pub fn datetime(t: f64) -> String {
    format!("{} {}", date(t), clock(t))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn units() {
        assert_eq!(bytes(15.0 * 1073741824.0), "15.0 GB");
        assert_eq!(bytes(1023.99 * 1024.0), "1.0 MB");
        assert_eq!(net(5_325_000.0), "42.6 Mbps");
        assert_eq!(plain(-0.0, Unit::Percent), "0%");
        assert_eq!(plain(f32::NAN, Unit::Watts), "N/A");
        assert_eq!(duration(90061.0), "1d 01:01:01");
        assert_eq!(span(3600), "1 hour");
        assert_eq!(nice_max(12_000_000.0 / 8.0, Unit::NetRate), 20_000_000.0 / 8.0);
        assert_eq!(nice_max(3.0 * 1048576.0, Unit::Rate), 4.0 * 1048576.0);
        assert_eq!(from_entry("2.5", Unit::Bytes), Some(2.5 * 1073741824.0));
        assert_eq!(from_entry("nan", Unit::Percent), None);
    }
}
