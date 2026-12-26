//! Alert rules: a condition has to hold for a while, and each rule rests between messages.
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct Rule {
    pub name: String,
    pub enabled: bool,
    /// Metric id, or "exit:NAME" to notice a program closing unexpectedly.
    pub target: String,
    pub above: bool,
    pub threshold: f32,
    pub seconds: u32,
    pub cooldown: u32,
    pub notify: bool,
    pub sound: bool,
}

impl Default for Rule {
    fn default() -> Self {
        Rule { name: String::new(), enabled: true, target: "cpu.usage".into(), above: true, threshold: 90.0, seconds: 10, cooldown: 300, notify: true, sound: false }
    }
}

pub fn defaults() -> Vec<Rule> {
    let r = |name: &str, target: &str, above, threshold, seconds| Rule { name: name.into(), target: target.into(), above, threshold, seconds, enabled: false, ..Default::default() };
    vec![
        r("CPU is hot", "cpu.temp", true, 90.0, 15),
        r("GPU is hot", "gpu.temp", true, 85.0, 15),
        r("Memory is almost full", "mem.usage", true, 90.0, 30),
        r("System drive is almost full", "fs./.used", true, 90.0, 60),
    ]
}

#[derive(Default, Clone)]
pub struct State {
    since: Option<f64>,
    last: Option<f64>,
    pub active: bool,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct Event {
    pub time: f64,
    pub name: String,
    pub text: String,
}

impl State {
    /// Feed one reading. True means a message is due now.
    pub fn step(&mut self, r: &Rule, now: f64, v: Option<f32>) -> bool {
        let bad = r.enabled && v.is_some_and(|v| if r.above { v > r.threshold } else { v < r.threshold });
        if !bad {
            self.since = None;
            self.active = false;
            return false;
        }
        let since = *self.since.get_or_insert(now);
        if now - since < r.seconds as f64 {
            return false;
        }
        let fresh = !self.active;
        self.active = true;
        // One message when it starts, none while it lasts, and a rest period between two starts.
        if !fresh || self.last.is_some_and(|l| now - l < r.cooldown as f64) {
            return false;
        }
        self.last = Some(now);
        true
    }

    /// Same rest period for programs that closed.
    pub fn closed(&mut self, r: &Rule, now: f64) -> bool {
        if !r.enabled || self.last.is_some_and(|l| now - l < r.cooldown as f64) {
            return false;
        }
        self.last = Some(now);
        true
    }
}

pub fn notify(title: &str, body: &str, sound: bool) {
    let (title, body) = (title.to_string(), body.to_string());
    let _ = std::thread::Builder::new().stack_size(512 << 10).spawn(move || {
        let Ok(bus) = zbus::blocking::Connection::session() else { return };
        let mut hints: std::collections::HashMap<&str, zbus::zvariant::Value> = Default::default();
        hints.insert("desktop-entry", "umbrella-monitor".into());
        if sound {
            hints.insert("sound-name", "dialog-warning".into());
        } else {
            hints.insert("suppress-sound", true.into());
        }
        let d = "org.freedesktop.Notifications";
        let args = ("Umbrella Monitor", 0u32, "umbrella-monitor", title, body, Vec::<&str>::new(), hints, -1i32);
        if let Err(e) = bus.call_method(Some(d), "/org/freedesktop/Notifications", Some(d), "Notify", &args) {
            eprintln!("notification failed: {e}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duration_cooldown_and_no_repeat() {
        let r = Rule { threshold: 90.0, seconds: 3, cooldown: 100, ..Default::default() };
        let mut s = State::default();
        let mut run = |from: i32, to: i32, v: f32| (from..to).filter(|t| s.step(&r, *t as f64, Some(v))).collect::<Vec<_>>();
        assert_eq!(run(0, 2, 95.0), [0; 0], "too short");
        assert_eq!(run(2, 3, 50.0), [0; 0]);
        assert_eq!(run(10, 60, 95.0), [13], "one message, not one per second");
        assert_eq!(run(60, 61, 50.0), [0; 0]);
        assert_eq!(run(61, 80, 95.0), [0; 0], "resting");
        assert_eq!(run(80, 81, 50.0), [0; 0]);
        assert_eq!(run(120, 130, 95.0), [123]);
        assert!(!s.step(&r, 200.0, None), "an unreadable sensor never raises an alert");
        assert!(!s.active);
    }
}
