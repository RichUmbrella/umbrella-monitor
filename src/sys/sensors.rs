//! hwmon temperatures and fans, and batteries.
use super::*;

struct Sensor {
    id: String,
    path: String,
    scale: f64,
}

pub struct Sensors {
    list: Vec<Sensor>,
    batteries: Vec<(String, String)>,
}

pub fn hwmons() -> Vec<(String, String)> {
    ls("/sys/class/hwmon")
        .into_iter()
        .filter_map(|h| {
            let d = format!("/sys/class/hwmon/{h}");
            Some((read(format!("{d}/name"))?, d))
        })
        .collect()
}

/// First temperature input of one of `chips` whose label matches; "" matches any label.
pub fn find(chips: &[&str], labels: &[&str]) -> Option<String> {
    let all = hwmons();
    for l in labels {
        for (_, d) in all.iter().filter(|(n, _)| chips.contains(&n.as_str())) {
            for f in ls(d).iter().filter(|f| f.starts_with("temp") && f.ends_with("_input")) {
                let label = read(format!("{d}/{}", f.replace("_input", "_label"))).unwrap_or_default();
                if l.is_empty() || label == *l {
                    return Some(format!("{d}/{f}"));
                }
            }
        }
    }
    None
}

fn chip_name(n: &str) -> String {
    match n {
        "k10temp" | "coretemp" | "zenpower" => "CPU".into(),
        "amdgpu" | "nouveau" | "i915" | "xe" => "GPU".into(),
        "nvme" => "NVMe drive".into(),
        "drivetemp" => "Drive".into(),
        "acpitz" => "ACPI thermal zone".into(),
        "gigabyte_wmi" | "asus_wmi_sensors" | "asusec" => "Motherboard".into(),
        o => o.into(),
    }
}

impl Sensors {
    pub fn new(m: &mut Metrics) -> Self {
        let mut list = vec![];
        for (chip, d) in hwmons() {
            let dev = std::fs::canonicalize(format!("{d}/device")).ok();
            let dev = dev.and_then(|p| p.file_name().map(|s| s.to_string_lossy().into_owned())).unwrap_or_default();
            let mut name = chip_name(&chip);
            if chip == "nvme" {
                name = read(format!("{d}/device/model")).map(|s| s.trim().to_string()).unwrap_or(name);
            }
            for f in ls(&d).iter().filter(|f| f.ends_with("_input")) {
                let base = f.trim_end_matches("_input");
                let (unit, scale, max, kind) = match base {
                    b if b.starts_with("temp") => (Unit::Celsius, 1000.0, Some(100.0), "Temperature"),
                    b if b.starts_with("fan") => (Unit::Rpm, 1.0, None, "Fan"),
                    _ => continue,
                };
                let path = format!("{d}/{f}");
                if num(&path).is_none() {
                    continue;
                }
                let n = base.trim_start_matches(char::is_alphabetic);
                let label = read(format!("{d}/{base}_label")).unwrap_or_else(|| format!("{kind} {n}"));
                let id = format!("sensor.{chip}.{dev}.{base}");
                m.add(&id, &format!("{name}: {label}"), &name, Cat::Sensors, unit, max);
                list.push(Sensor { id, path, scale });
            }
        }
        if !m.infos.iter().any(|i| i.id.starts_with("sensor.") && i.unit == Unit::Rpm) {
            m.missing("sensor.fan", "Fan speeds", "Motherboard", Cat::Sensors, Unit::Rpm, "No fan sensor driver is loaded for this motherboard");
        }
        let mut batteries = vec![];
        for b in ls("/sys/class/power_supply") {
            let d = format!("/sys/class/power_supply/{b}");
            if read(format!("{d}/type")).as_deref() != Some("Battery") {
                continue;
            }
            // Mice and headsets report here too, some only as a coarse level.
            if num(format!("{d}/capacity")).is_none() {
                continue;
            }
            let name = read(format!("{d}/model_name")).filter(|s| !s.is_empty()).unwrap_or_else(|| "Battery".into());
            let id = format!("battery.{b}");
            m.add(&id, &format!("{name} charge"), &name, Cat::Other, Unit::Percent, Some(100.0));
            if num(format!("{d}/power_now")).is_some() {
                m.add(&format!("{id}.power"), &format!("{name} power draw"), &name, Cat::Other, Unit::Watts, None);
            }
            batteries.push((id, d));
        }
        if batteries.is_empty() {
            m.missing("battery", "Battery charge", "Battery", Cat::Other, Unit::Percent, "No battery was found");
        }
        Sensors { list, batteries }
    }

    pub fn sample(&mut self, m: &mut Metrics) {
        for s in &self.list {
            m.set(&s.id, num(&s.path).map(|v| v / s.scale));
        }
        for (id, d) in &self.batteries {
            m.set(id, num(format!("{d}/capacity")));
            m.set(&format!("{id}.power"), num(format!("{d}/power_now")).map(|v| v / 1e6));
        }
    }
}
