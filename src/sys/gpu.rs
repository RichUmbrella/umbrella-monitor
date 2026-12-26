//! AMD (amdgpu), Intel (i915/xe) and NVIDIA (NVML) graphics.
use super::*;
use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor};
use nvml_wrapper::Nvml;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Amd,
    Intel,
    Nvidia,
}

pub struct Gpu {
    pub id: String,
    pub name: String,
    pub pdev: String,
    pub kind: Kind,
    pub driver: String,
    pub vram: f64,
    dev: String,
    hw: Option<String>,
    nv: Option<u32>,
    power_file: Option<String>,
    energy: Counter,
}

pub struct Gpus {
    pub list: Vec<Gpu>,
    nvml: Option<Nvml>,
}

/// Busy percentage per (PCI address, engine), summed over the processes we may inspect.
pub type Engines = HashMap<(String, String), f64>;

const ENGINES: [(&str, &str, &[&str]); 4] = [
    ("gfx", "Graphics utilization", &["gfx", "render", "rcs"]),
    ("compute", "Compute utilization", &["compute", "ccs"]),
    ("enc", "Video encoding", &["enc", "enc_1", "vcn-enc"]),
    ("dec", "Video decoding", &["dec", "vcn", "video", "vcs"]),
];

fn amd_name(dev: &str) -> Option<String> {
    let id = read(format!("{dev}/device"))?;
    let rev = read(format!("{dev}/revision"))?;
    let (id, rev) = (id.trim_start_matches("0x").to_uppercase(), rev.trim_start_matches("0x").to_uppercase());
    let ids = read("/usr/share/libdrm/amdgpu.ids")?;
    ids.lines().find_map(|l| {
        let mut f = l.split(',').map(str::trim);
        (f.next()?.eq_ignore_ascii_case(&id) && f.next()?.eq_ignore_ascii_case(&rev)).then(|| f.next().map(Into::into))?
    })
}

impl Gpus {
    pub fn new(m: &mut Metrics) -> Self {
        let mut list = vec![];
        let mut nvml = None;
        for card in ls("/sys/class/drm").into_iter().filter(|c| c.starts_with("card") && !c.contains('-')) {
            let dev = format!("/sys/class/drm/{card}/device");
            let Some(vendor) = read(format!("{dev}/vendor")) else { continue };
            let kind = match vendor.as_str() {
                "0x1002" => Kind::Amd,
                "0x8086" => Kind::Intel,
                "0x10de" => Kind::Nvidia,
                _ => continue,
            };
            let pdev = std::fs::canonicalize(&dev).ok().and_then(|p| Some(p.file_name()?.to_str()?.to_string())).unwrap_or_default();
            let pci = || pci_name(&vendor, &read(format!("{dev}/device")).unwrap_or_default());
            let mut name = (kind == Kind::Amd).then(|| amd_name(&dev)).flatten().or_else(|| {
                pci().map(|(v, d)| {
                    // "Navi 21 [Radeon RX 6800]" -> the marketing name in brackets
                    let d = d.split_once('[').map(|(_, r)| r.trim_end_matches(']').to_string()).unwrap_or(d);
                    format!("{} {d}", v.split_whitespace().next().unwrap_or(""))
                })
            });
            let mut nv = None;
            if kind == Kind::Nvidia {
                if nvml.is_none() {
                    nvml = Nvml::init().ok();
                }
                if let Some(d) = nvml.as_ref().and_then(|n| n.device_by_pci_bus_id(pdev.as_str()).ok()) {
                    nv = d.index().ok();
                    name = d.name().ok().or(name);
                }
            }
            let drv = std::fs::canonicalize(format!("{dev}/driver")).ok().and_then(|p| Some(p.file_name()?.to_str()?.to_string()));
            let version = nvml
                .as_ref()
                .filter(|_| nv.is_some())
                .and_then(|n| n.sys_driver_version().ok())
                .unwrap_or_else(|| format!("Linux {}", read("/proc/sys/kernel/osrelease").unwrap_or_default()));
            let hw = ls(format!("{dev}/hwmon")).first().map(|h| format!("{dev}/hwmon/{h}"));
            list.push(Gpu {
                id: String::new(),
                name: name.unwrap_or_else(|| "Graphics card".into()),
                pdev,
                kind,
                driver: format!("{} ({version})", drv.unwrap_or_else(|| "none".into())),
                vram: num(format!("{dev}/mem_info_vram_total")).unwrap_or(0.0),
                dev,
                hw,
                nv,
                power_file: None,
                energy: Counter::default(),
            });
        }
        let mut g = Gpus { list, nvml };
        for i in 0..g.list.len() {
            if let Some(d) = g.nv(i) {
                g.list[i].vram = d.memory_info().map(|x| x.total as f64).unwrap_or(0.0);
            }
        }
        // The card with the most memory is the main one, so "gpu" is never the integrated chip.
        g.list.sort_by(|a, b| b.vram.total_cmp(&a.vram));
        for i in 0..g.list.len() {
            g.list[i].id = if i == 0 { "gpu".into() } else { format!("gpu{}", i + 1) };
            g.register(i, m);
        }
        if g.list.is_empty() {
            m.missing("gpu.usage", "Overall utilization", "Graphics card", Cat::Gpu, Unit::Percent, "No supported graphics card was found");
        }
        g
    }

    fn nv(&self, i: usize) -> Option<nvml_wrapper::Device<'_>> {
        self.nvml.as_ref()?.device_by_index(self.list[i].nv?).ok()
    }

    fn register(&mut self, i: usize, m: &mut Metrics) {
        let nv = self.nv(i).is_some();
        let g = &mut self.list[i];
        let (id, n, c) = (g.id.clone(), g.name.clone(), Cat::Gpu);
        let mut reg = |k: &str, name: &str, unit: Unit, max: Option<f32>, ok: bool, why: &str| {
            let id = format!("{id}.{k}");
            if ok {
                m.add(&id, name, &n, c, unit, max)
            } else {
                m.missing(&id, name, &n, c, unit, why)
            }
        };
        let hw = |f: &str| g.hw.as_ref().map(|h| format!("{h}/{f}")).filter(|p| num(p).is_some());
        let no = "The graphics driver does not report it";
        let amd = g.kind == Kind::Amd;
        let busy = nv || num(format!("{}/gpu_busy_percent", g.dev)).is_some() || g.kind == Kind::Intel;
        reg("usage", "Overall utilization", Unit::Percent, Some(100.0), busy, no);
        for (k, name, _) in ENGINES {
            let ok = if nv { k == "enc" || k == "dec" } else { amd || g.kind == Kind::Intel };
            reg(k, name, Unit::Percent, Some(100.0), ok, no);
        }
        reg("video", "Video engine (encode and decode)", Unit::Percent, Some(100.0), num(format!("{}/vcn_busy_percent", g.dev)).is_some(), no);
        reg("vram", "VRAM usage", Unit::Percent, Some(100.0), g.vram > 0.0, "This graphics chip shares system memory");
        reg("vramused", "VRAM in use", Unit::Bytes, Some(g.vram as f32), g.vram > 0.0, "This graphics chip shares system memory");
        reg("temp", "Core temperature", Unit::Celsius, Some(110.0), nv || hw("temp1_input").is_some(), no);
        let junction = hw("temp2_input").is_some() && g.hw.as_ref().is_some_and(|h| read(format!("{h}/temp2_label")).as_deref() == Some("junction"));
        reg("hotspot", "Hotspot temperature", Unit::Celsius, Some(110.0), junction, no);
        reg("memtemp", "Memory temperature", Unit::Celsius, Some(110.0), hw("temp3_input").is_some(), no);
        g.power_file = hw("power1_average").or_else(|| hw("power1_input"));
        let cap = hw("power1_cap").and_then(num).map(|v| (v / 1e6) as f32);
        reg("power", "Power consumption", Unit::Watts, cap, nv || g.power_file.is_some() || hw("energy1_input").is_some(), no);
        let intel_f = num(format!("{}/drm/{}/gt_cur_freq_mhz", g.dev, card_of(&g.dev))).is_some();
        reg("clock", "Core clock speed", Unit::MHz, None, nv || hw("freq1_input").is_some() || intel_f, no);
        reg("memclock", "Memory clock speed", Unit::MHz, None, nv || hw("freq2_input").is_some(), no);
        reg("fan", "Fan speed", if nv { Unit::Percent } else { Unit::Rpm }, None, nv || hw("fan1_input").is_some(), no);
    }

    /// Returns GPU use per process from NVML: pid -> (percent, VRAM bytes).
    pub fn sample(&mut self, m: &mut Metrics, eng: Option<&Engines>, dt: f64) -> HashMap<i32, (f32, f64)> {
        let mut per = HashMap::new();
        for i in 0..self.list.len() {
            let id = |k: &str| format!("{}.{k}", self.list[i].id);
            if let Some(d) = self.nv(i) {
                let u = d.utilization_rates().ok();
                m.set(&id("usage"), u.map(|u| u.gpu as f64));
                if let Ok(x) = d.memory_info() {
                    m.set(&id("vram"), Some(x.used as f64 / x.total as f64 * 100.0));
                    m.set(&id("vramused"), Some(x.used as f64));
                }
                m.set(&id("temp"), d.temperature(TemperatureSensor::Gpu).ok().map(f64::from));
                m.set(&id("power"), d.power_usage().ok().map(|v| v as f64 / 1000.0));
                m.set(&id("clock"), d.clock_info(Clock::Graphics).ok().map(f64::from));
                m.set(&id("memclock"), d.clock_info(Clock::Memory).ok().map(f64::from));
                m.set(&id("fan"), d.fan_speed(0).ok().map(f64::from));
                m.set(&id("enc"), d.encoder_utilization().ok().map(|u| u.utilization as f64));
                m.set(&id("dec"), d.decoder_utilization().ok().map(|u| u.utilization as f64));
                let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_micros() as u64);
                for s in d.process_utilization_stats(since.saturating_sub(2_000_000)).unwrap_or_default() {
                    per.entry(s.pid as i32).or_insert((0.0, 0.0)).0 = s.sm_util as f32;
                }
                let mut ps = d.running_graphics_processes().unwrap_or_default();
                ps.extend(d.running_compute_processes().unwrap_or_default());
                for p in ps {
                    if let nvml_wrapper::enums::device::UsedGpuMemory::Used(b) = p.used_gpu_memory {
                        per.entry(p.pid as i32).or_insert((0.0, 0.0)).1 = b as f64;
                    }
                }
                continue;
            }
            // Reading sensors would wake a laptop GPU that is powered down.
            if read(format!("{}/power/runtime_status", self.list[i].dev)).as_deref() == Some("suspended") {
                for k in ["usage", "vram", "vramused", "temp", "hotspot", "memtemp", "power", "clock", "memclock", "fan", "video"] {
                    m.set(&id(k), None);
                }
                continue;
            }
            let g = &self.list[i];
            let sum = |names: &[&str]| -> f64 {
                eng.into_iter().flatten().filter(|((p, e), _)| *p == g.pdev && names.contains(&e.as_str())).map(|(_, v)| v).sum::<f64>().min(100.0)
            };
            let mut top = 0.0f64;
            for (k, _, names) in ENGINES {
                let v = sum(names);
                top = top.max(v);
                // Without a process scan this round, the last value stands.
                if eng.is_some() {
                    m.set(&id(k), Some(v));
                }
            }
            let f = |n: &str| num(format!("{}/{n}", g.dev));
            if g.kind != Kind::Intel {
                m.set(&id("usage"), f("gpu_busy_percent"));
            } else if eng.is_some() {
                m.set(&id("usage"), Some(top));
            }
            m.set(&id("video"), f("vcn_busy_percent"));
            if let Some(u) = f("mem_info_vram_used").filter(|_| g.vram > 0.0) {
                m.set(&id("vram"), Some(u / g.vram * 100.0));
                m.set(&id("vramused"), Some(u));
            }
            let Some(hw) = g.hw.clone() else { continue };
            let h = |n: &str| num(format!("{hw}/{n}"));
            m.set(&id("temp"), h("temp1_input").map(|v| v / 1000.0));
            m.set(&id("hotspot"), h("temp2_input").map(|v| v / 1000.0));
            m.set(&id("memtemp"), h("temp3_input").map(|v| v / 1000.0));
            let igt = num(format!("{}/drm/{}/gt_cur_freq_mhz", g.dev, card_of(&g.dev)));
            m.set(&id("clock"), h("freq1_input").map(|v| v / 1e6).or(igt));
            m.set(&id("memclock"), h("freq2_input").map(|v| v / 1e6));
            m.set(&id("fan"), h("fan1_input"));
            let p = g.power_file.as_ref().and_then(num).map(|v| v / 1e6);
            let e = if p.is_none() { h("energy1_input") } else { None };
            let e = e.and_then(|e| self.list[i].energy.rate(e, dt)).map(|uj| uj / 1e6);
            let pid = format!("{}.power", self.list[i].id);
            m.set(&pid, p.or(e));
        }
        per
    }
}

fn card_of(dev: &str) -> &str {
    dev.trim_start_matches("/sys/class/drm/").split('/').next().unwrap_or("card0")
}
