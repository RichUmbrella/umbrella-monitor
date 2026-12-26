//! An invented computer, for screenshots only. Built with `--features demo`; normal builds do not contain it.
use crate::sys::{procs::Proc, sampler::*, Cat, Metrics, Unit};
use std::sync::{mpsc::Sender, Arc};
use std::time::Duration;

const CPU: &str = "Sample CPU 12-Core";
const GPU: &str = "Sample GPU 16 GB";
const GB: f64 = 1073741824.0;

/// Smooth, repeatable movement around a middle value.
fn wave(t: f64, seed: f64, mid: f64, swing: f64) -> f64 {
    let s = |p: f64, k: f64| (t / p + seed * k).sin();
    (mid + swing * (0.5 * s(9.0, 1.7) + 0.3 * s(3.1, 2.9) + 0.2 * s(1.3, 4.1))).max(0.0)
}

/// Name, app id, processes, CPU, MB, disk B/s, network B/s, GPU, belongs to the system
type App = (&'static str, &'static str, u32, f64, f64, f64, f64, f64, bool);
const APPS: [App; 23] = [
    ("blender", "blender", 1, 18.4, 3120.0, 2.1e6, 0.0, 46.0, false),
    ("browsella", "browsella", 12, 6.2, 1240.0, 4.2e5, 1.6e6, 7.5, false),
    ("obs", "com.obsproject.Studio", 2, 4.8, 612.0, 6.4e6, 7.4e5, 9.2, false),
    ("umbrellalib", "UmbrellaLib", 1, 2.1, 164.0, 1.4e5, 0.0, 2.2, false),
    ("fedora-marketplace", "io.github.FedoraMarketplace", 1, 1.6, 142.0, 3.1e5, 4.6e5, 0.6, false),
    ("umbrella-rgb", "umbrella-rgb", 1, 1.5, 58.0, 0.0, 0.0, 0.2, false),
    ("kwin_wayland", "", 1, 1.4, 148.0, 0.0, 0.0, 3.1, false),
    ("plasmashell", "org.kde.plasmashell", 1, 0.9, 386.0, 0.0, 0.0, 0.8, false),
    ("vlc", "vlc", 1, 0.8, 214.0, 9.1e5, 0.0, 1.9, false),
    ("soffice.bin", "libreoffice-writer", 1, 0.6, 342.0, 0.0, 0.0, 0.0, false),
    ("kate", "org.kde.kate", 2, 0.4, 176.0, 0.0, 0.0, 0.0, false),
    ("pipewire", "", 1, 0.4, 18.0, 0.0, 0.0, 0.0, false),
    ("konsole", "org.kde.konsole", 3, 0.3, 94.0, 0.0, 0.0, 0.0, false),
    ("dolphin", "org.kde.dolphin", 1, 0.2, 121.0, 1.2e5, 0.0, 0.0, false),
    ("umbrella-monitor", "umbrella-monitor", 1, 0.2, 61.0, 0.0, 0.0, 0.1, false),
    ("NetworkManager", "", 1, 0.1, 14.0, 0.0, 0.0, 0.0, true),
    ("systemd", "", 1, 0.1, 9.0, 0.0, 0.0, 0.0, true),
    ("wireplumber", "", 1, 0.1, 12.0, 0.0, 0.0, 0.0, false),
    ("dbus-broker", "", 1, 0.1, 5.0, 0.0, 0.0, 0.0, true),
    ("systemd-journald", "", 1, 0.0, 22.0, 0.0, 0.0, 0.0, true),
    ("cupsd", "", 1, 0.0, 6.0, 0.0, 0.0, 0.0, true),
    ("polkitd", "", 1, 0.0, 5.0, 0.0, 0.0, 0.0, true),
    ("bluetoothd", "", 1, 0.0, 3.0, 0.0, 0.0, 0.0, true),
];

fn procs(t: f64) -> Vec<Proc> {
    let mut v = vec![];
    for (i, a) in APPS.iter().enumerate() {
        for n in 0..a.2 {
            let part = if a.2 == 1 { 1.0 } else if n == 0 { 0.6 } else { 0.4 / (a.2 - 1) as f64 };
            let x = |base: f64, k: f64| wave(t, i as f64 + k, base, base * 0.35) * part;
            let own = |x: f64| (!a.8).then_some(x);
            let pid = 1000 + i as i32 * 60 + n as i32;
            v.push(Proc {
                pid, ppid: if n == 0 { 1 } else { pid - n as i32 }, start: 900 + pid as u64, name: a.0.into(), exe: format!("/usr/bin/{}", a.0).into(), cmd: a.0.into(),
                uid: if a.8 { 0 } else { 1000 }, app: a.1.into(), state: 'S', nice: 0, threads: 8, kernel: false,
                cpu: x(a.3, 0.0) as f32, mem: a.4 * 1048576.0 * part, read: own(x(a.5, 1.0) * 0.4), write: own(x(a.5, 2.0) * 0.6),
                down: own(x(a.6, 3.0) * 0.9), up: own(x(a.6, 4.0) * 0.1), gpu: own(x(a.7, 5.0)).map(|g| g as f32), vram: own(a.7 * 6e7 * part),
            });
        }
    }
    v
}

/// Id, name, device, category, unit, full scale, middle value, swing
type M = (&'static str, &'static str, &'static str, Cat, Unit, Option<f32>, f64, f64);
fn metrics() -> Vec<M> {
    use Cat::*;
    use Unit::*;
    let (pc, ram, d0, d1, all, lan) = (Some(100.0), "32 GB DDR5", "Sample NVMe SSD 1 TB", "Sample SATA SSD 2 TB", "All adapters", "Sample Ethernet");
    vec![
        ("cpu.usage", "Overall utilization", CPU, Cpu, Percent, pc, 36.0, 22.0),
        ("cpu.freq", "Clock speed (average)", CPU, Cpu, MHz, Some(5200.0), 4620.0, 420.0),
        ("cpu.freqmax", "Clock speed (fastest core)", CPU, Cpu, MHz, Some(5200.0), 5080.0, 90.0),
        ("cpu.temp", "Temperature", CPU, Cpu, Celsius, pc, 57.0, 6.0),
        ("cpu.power", "Package power", CPU, Cpu, Watts, None, 74.0, 28.0),
        ("cpu.load1", "Load average, 1 minute", CPU, Cpu, Load, None, 4.1, 1.2),
        ("cpu.load5", "Load average, 5 minutes", CPU, Cpu, Load, None, 3.6, 0.3),
        ("gpu.usage", "Overall utilization", GPU, Gpu, Percent, pc, 68.0, 24.0),
        ("gpu.gfx", "3D", GPU, Gpu, Percent, pc, 58.0, 26.0),
        ("gpu.compute", "Compute", GPU, Gpu, Percent, pc, 21.0, 20.0),
        ("gpu.video", "Video", GPU, Gpu, Percent, pc, 14.0, 8.0),
        ("gpu.enc", "Video encode", GPU, Gpu, Percent, pc, 24.0, 12.0),
        ("gpu.dec", "Video decode", GPU, Gpu, Percent, pc, 9.0, 6.0),
        ("gpu.vram", "VRAM usage", GPU, Gpu, Percent, pc, 46.0, 3.0),
        ("gpu.vramused", "VRAM in use", GPU, Gpu, Bytes, Some((16.0 * GB) as f32), 7.4 * GB, 0.4 * GB),
        ("gpu.temp", "Core temperature", GPU, Gpu, Celsius, Some(110.0), 58.0, 4.0),
        ("gpu.hotspot", "Hotspot temperature", GPU, Gpu, Celsius, Some(110.0), 69.0, 5.0),
        ("gpu.memtemp", "Memory temperature", GPU, Gpu, Celsius, Some(110.0), 64.0, 3.0),
        ("gpu.power", "Power consumption", GPU, Gpu, Watts, None, 186.0, 48.0),
        ("gpu.clock", "Core clock speed", GPU, Gpu, MHz, None, 2540.0, 160.0),
        ("gpu.memclock", "Memory clock speed", GPU, Gpu, MHz, None, 2250.0, 0.0),
        ("gpu.fan", "Fan speed", GPU, Gpu, Rpm, None, 1180.0, 60.0),
        ("mem.usage", "RAM usage", ram, Memory, Percent, pc, 44.0, 0.0),
        ("mem.used", "Memory in use", ram, Memory, Bytes, Some((32.0 * GB) as f32), 14.1 * GB, 0.0),
        ("mem.available", "Available memory", ram, Memory, Bytes, None, 17.9 * GB, 0.0),
        ("mem.cached", "Cached memory", ram, Memory, Bytes, None, 9.3 * GB, 0.0),
        ("mem.swap", "Swap usage", ram, Memory, Percent, pc, 4.0, 0.0),
        ("mem.swapused", "Swap in use", ram, Memory, Bytes, None, 0.3 * GB, 0.0),
        ("disk.nvme0n1.util", "Active time", d0, Storage, Percent, pc, 18.0, 26.0),
        ("disk.nvme0n1.read", "Read speed", d0, Storage, Rate, None, 5.2e7, 6e7),
        ("disk.nvme0n1.write", "Write speed", d0, Storage, Rate, None, 3.1e7, 3e7),
        ("disk.nvme0n1.latency", "Response time", d0, Storage, Ms, None, 0.3, 0.2),
        ("disk.nvme0n1.temp", "Drive temperature", d0, Storage, Celsius, pc, 41.0, 1.0),
        ("disk.sda.util", "Active time", d1, Storage, Percent, pc, 3.0, 5.0),
        ("net.down", "Download speed", all, Network, NetRate, None, 6.2e6, 4.4e6),
        ("net.up", "Upload speed", all, Network, NetRate, None, 1.5e6, 9e5),
        ("net.eth0.down", "Download speed", lan, Network, NetRate, None, 6.2e6, 4.4e6),
        ("net.eth0.up", "Upload speed", lan, Network, NetRate, None, 1.5e6, 9e5),
        ("sys.procs", "Running processes", "System", Other, Count, None, 214.0, 0.0),
        ("sys.threads", "Running threads", "System", Other, Count, None, 1862.0, 0.0),
        ("sys.uptime", "System uptime", "System", Other, Seconds, None, 14520.0, 0.0),
    ]
}

pub fn start(sink: impl FnMut(Snapshot) + Send + 'static) -> Sender<Cmd> {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut sink = sink;
    std::thread::spawn(move || {
        let mut m = Metrics::default();
        let all = metrics();
        all.iter().for_each(|x| m.add(x.0, x.1, x.2, x.3, x.4, x.5));
        for i in 0..24 {
            m.add(&format!("cpu.t{i}"), &format!("Thread {i} utilization"), CPU, Cat::Cpu, Unit::Percent, Some(100.0));
        }
        let hw = Arc::new(HwFacts {
            cpu: CPU.into(), cores: 12, threads: 24,
            gpus: vec![("gpu".into(), GPU.into(), "sample driver".into(), "0000:01:00.0".into(), 16.0 * GB)],
            disks: vec![("nvme0n1".into(), "Sample NVMe SSD 1 TB".into(), 1_000_204_886_016, vec!["/".into()]), ("sda".into(), "Sample SATA SSD 2 TB".into(), 2_000_398_934_016, vec![])],
            system_disk: "nvme0n1".into(),
            nets: vec![("eth0".into(), "Sample Ethernet".into(), true)],
        });
        let begin = now();
        // The past minutes first, so the graphs are full at once.
        for step in -300i64.. {
            let t = step as f64;
            for (i, x) in all.iter().enumerate() {
                // Values that belong together move together.
                let seed = match x.0 { "net.eth0.down" => 32.0, "net.eth0.up" => 33.0, "net.down" => 32.0, "net.up" => 33.0, _ => i as f64 };
                let v = wave(t, seed, x.6, x.7);
                m.set(x.0, Some(if x.0 == "sys.uptime" { x.6 + t } else if x.4 == Unit::Percent { v.min(100.0) } else { v }));
            }
            for i in 0..24 {
                m.set(&format!("cpu.t{i}"), Some(wave(t, i as f64 * 1.3, 36.0, 40.0).min(100.0)));
            }
            sink(Snapshot { time: begin + t, infos: m.infos.clone(), values: m.values.clone(), procs: (step >= -1).then(|| procs(t)), hw: hw.clone() });
            if step >= 0 {
                std::thread::sleep(Duration::from_secs(1));
            }
            while rx.try_recv().is_ok() {}
        }
    });
    tx
}

/// Facts beside the graphs, in place of the real hardware.
pub fn facts(kind: &str) -> Vec<(String, String)> {
    let v: &[(&str, &str)] = match kind {
        "cpu" => &[("Architecture", "x86_64"), ("Supported speeds", "600 MHz to 5.20 GHz"), ("Power profile", "balanced"), ("L2 cache", "12.0 MB"), ("L3 cache", "64.0 MB")],
        "mem" => &[("Type", "DDR5 DIMM"), ("Capacity", "2 x 16.0 GB"), ("Speed", "6000 MT/s")],
        "disk" => &[("Capacity", "1.0 TB"), ("Connection", "NVMe"), ("Type", "Solid state drive")],
        _ => &[("State", "Connected"), ("Type", "Ethernet"), ("Speed", "1000 Mbps")],
    };
    v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}
