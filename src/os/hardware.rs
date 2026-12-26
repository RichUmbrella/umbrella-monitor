//! Static hardware inventory for the Hardware page. Serial numbers are left out on purpose,
//! because this list is meant to be copied and shared.
use crate::fmt;
use crate::sys::sampler::HwFacts;
use crate::sys::{cpu, disk, ls, mem, net, num, pci_name, read, sensors};

pub struct Section {
    pub title: String,
    pub icon: &'static str,
    pub summary: String,
    /// A row with an empty value is a sub-heading.
    pub rows: Vec<(String, String)>,
}

struct B(Vec<(String, String)>);

impl B {
    fn head(&mut self, t: impl Into<String>) {
        self.0.push((t.into(), String::new()));
    }
    fn add(&mut self, k: &str, v: impl Into<Option<String>>) {
        if let Some(v) = v.into().map(|v| v.trim().to_string()).filter(|v| !v.is_empty() && v != "Unknown" && v != "Not Specified" && v != "Default string") {
            self.0.push((k.into(), v));
        }
    }
}

pub fn cpu_rows() -> Vec<(String, String)> {
    #[cfg(feature = "demo")]
    if true {
        return crate::demo::facts("cpu");
    }
    let mut b = B(vec![]);
    let info = read("/proc/cpuinfo").unwrap_or_default();
    let get = |k: &str| info.lines().find(|l| l.split(':').next().is_some_and(|x| x.trim() == k)).and_then(|l| l.split(':').nth(1)).map(|v| v.trim().to_string());
    b.add("Model", cpu::model());
    b.add("Manufacturer", get("vendor_id").map(|v| match v.as_str() {
        "AuthenticAMD" => "AMD".into(),
        "GenuineIntel" => "Intel".into(),
        _ => v,
    }));
    b.add("Architecture", std::env::consts::ARCH.to_string());
    let c = "/sys/devices/system/cpu/cpu0";
    let f = |n: &str| num(format!("{c}/cpufreq/{n}")).map(|v| fmt::freq(v / 1000.0));
    b.add("Supported speeds", f("cpuinfo_min_freq").zip(f("cpuinfo_max_freq")).map(|(a, b)| format!("{a} to {b}")));
    b.add("Frequency driver", read(format!("{c}/cpufreq/scaling_driver")));
    b.add("Power profile", read(format!("{c}/cpufreq/scaling_governor")));
    // Caches are listed per thread; those shared by other threads are counted once.
    let mut caches: std::collections::BTreeMap<(String, String), (f64, std::collections::HashSet<String>)> = Default::default();
    for cpu in ls("/sys/devices/system/cpu").iter().filter(|n| n.strip_prefix("cpu").is_some_and(|r| r.parse::<u32>().is_ok())) {
        for i in ls(format!("/sys/devices/system/cpu/{cpu}/cache")).iter().filter(|n| n.starts_with("index")) {
            let d = format!("/sys/devices/system/cpu/{cpu}/cache/{i}");
            let g = |n: &str| read(format!("{d}/{n}")).unwrap_or_default();
            let kib = g("size").trim_end_matches('K').parse::<f64>().unwrap_or(0.0);
            let e = caches.entry((g("level"), g("type"))).or_insert((kib, Default::default()));
            e.1.insert(g("shared_cpu_list"));
        }
    }
    for ((l, t), (kib, set)) in caches {
        let t = if t == "Unified" { "cache".into() } else { format!("{} cache", t.to_lowercase()) };
        b.add(&format!("L{l} {t}"), fmt::bytes(kib * 1024.0 * set.len() as f64));
    }
    let flags = get("flags").unwrap_or_default();
    let virt = flags.split(' ').find_map(|f| match f {
        "svm" => Some("Available (AMD-V)"),
        "vmx" => Some("Available (Intel VT-x)"),
        _ => None,
    });
    b.add("Virtualization", virt.unwrap_or("Not available or turned off in firmware").to_string());
    b.add("Microcode", get("microcode"));
    b.0
}

pub fn net_rows(n: &str) -> Vec<(String, String)> {
    #[cfg(feature = "demo")]
    if true {
        return crate::demo::facts("net");
    }
    let mut b = B(vec![]);
    let d = format!("/sys/class/net/{n}");
    b.add("State", read(format!("{d}/operstate")).map(|s| match s.as_str() {
        "up" => "Connected".into(),
        "down" => "Not connected".into(),
        _ => "Active".into(),
    }));
    b.add("Link speed", num(format!("{d}/speed")).filter(|s| *s > 0.0).map(|s| if s >= 1000.0 { format!("{} Gbps", s / 1000.0) } else { format!("{s} Mbps") }));
    b.add("Type", (std::path::Path::new(&format!("{d}/wireless")).exists()).then(|| "Wi-Fi".to_string()));
    b.add("Driver", std::fs::read_link(format!("{d}/device/driver")).ok().and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned())));
    b.add("MTU", read(format!("{d}/mtu")));
    for ip in net::addresses().remove(n).unwrap_or_default() {
        b.add(if ip.contains(':') { "IPv6 address" } else { "IPv4 address" }, ip);
    }
    b.0
}

pub fn disk_rows(name: &str) -> Vec<(String, String)> {
    #[cfg(feature = "demo")]
    if true {
        return crate::demo::facts("disk");
    }
    let mut b = B(vec![]);
    let d = format!("/sys/block/{name}");
    b.add("Device", format!("/dev/{name}"));
    b.add("Manufacturer", read(format!("{d}/device/vendor")).filter(|v| !v.starts_with("0x")));
    b.add("Capacity", num(format!("{d}/size")).map(|s| fmt::bytes(s * 512.0)));
    let real = std::fs::canonicalize(&d).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let bus = if name.starts_with("nvme") { "NVMe" } else if real.contains("/usb") { "USB" } else if real.contains("/ata") { "SATA" } else { "" };
    b.add("Connection", bus.to_string());
    b.add("Type", num(format!("{d}/queue/rotational")).map(|r| if r > 0.0 { "Hard disk or USB storage" } else { "Solid state drive" }.to_string()));
    b.add("Firmware", read(format!("{d}/device/firmware_rev")).or_else(|| read(format!("{d}/device/rev"))));
    for (mp, dev) in disk::mounts().iter().filter(|(_, dev)| disk::parent_disk(dev).as_deref() == Some(name)) {
        if let Some((t, a)) = disk::space(mp) {
            b.add(&format!("Mounted at {mp}"), format!("{} free of {} ({})", fmt::bytes(a), fmt::bytes(t), dev.trim_start_matches("/dev/")));
        }
    }
    b.0
}

pub fn memory_rows() -> Vec<(String, String)> {
    #[cfg(feature = "demo")]
    if true {
        return crate::demo::facts("mem");
    }
    let mut b = B(vec![]);
    for m in mem::modules() {
        let g = |k: &str| m.get(k).cloned();
        let slot = g("LOCATOR").unwrap_or_else(|| "Module".into());
        b.head(match g("BANK_LOCATOR") {
            Some(k) => format!("{slot}, {}", k.to_lowercase()),
            None => slot,
        });
        b.add("Capacity", g("SIZE").and_then(|s| s.parse().ok()).map(fmt::bytes));
        b.add("Type", g("TYPE").map(|t| format!("{t} {}", g("FORM_FACTOR").unwrap_or_default())));
        b.add("Speed", g("CONFIGURED_SPEED_MTS").map(|s| format!("{s} MT/s")));
        b.add("Manufacturer", g("MANUFACTURER"));
        b.add("Part number", g("PART_NUMBER"));
    }
    b.0
}

/// (name, native resolution, size) from a monitor's EDID block.
fn edid(b: &[u8]) -> Option<(String, String, String)> {
    if b.len() < 128 || b[..8] != [0, 255, 255, 255, 255, 255, 255, 0] {
        return None;
    }
    let mut name = String::new();
    let mut res = String::new();
    for d in b[54..126].chunks(18) {
        if d[0] == 0 && d[1] == 0 {
            if d[3] == 0xfc {
                name = d[5..].iter().take_while(|c| **c != 10).map(|c| *c as char).collect::<String>().trim().into();
            }
        } else if res.is_empty() {
            let (w, h) = (d[2] as u32 | (d[4] as u32 & 0xf0) << 4, d[5] as u32 | (d[7] as u32 & 0xf0) << 4);
            res = format!("{w} × {h}");
        }
    }
    let (w, h) = (b[21] as f64, b[22] as f64);
    let size = if w > 0.0 { format!("{:.1} inches", (w * w + h * h).sqrt() / 2.54) } else { String::new() };
    Some((name, res, size))
}

pub fn os_rows() -> Vec<(String, String)> {
    let mut b = B(vec![]);
    let os = read("/etc/os-release").unwrap_or_default();
    b.add("Distribution", os.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|s| s.trim_matches('"').to_string()));
    b.add("Kernel", read("/proc/sys/kernel/osrelease").map(|k| format!("Linux {k}")));
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    b.add("Desktop", format!("{} {}", env("XDG_CURRENT_DESKTOP"), env("KDE_SESSION_VERSION")));
    b.add("Display system", match env("XDG_SESSION_TYPE").as_str() {
        "wayland" => "Wayland".to_string(),
        "x11" => "X11".into(),
        o => o.into(),
    });
    b.add("Started", read("/proc/uptime").and_then(|u| u.split(' ').next()?.parse::<f64>().ok()).map(|u| fmt::datetime(crate::sys::sampler::now() - u)));
    b.0
}

pub fn all(hw: &HwFacts, m: &crate::store::Store) -> Vec<Section> {
    let mut out = vec![];
    let mut push = |title: &str, icon: &'static str, summary: String, rows: Vec<(String, String)>| {
        if !rows.is_empty() {
            out.push(Section { title: title.into(), icon, summary, rows });
        }
    };
    let find = |r: &[(String, String)], k: &str| r.iter().find(|x| x.0 == k).map(|x| x.1.clone()).unwrap_or_default();

    let mut c = cpu_rows();
    c.insert(1, ("Cores and threads".into(), format!("{} cores, {} threads", hw.cores, hw.threads)));
    push("Processor", "cpu", hw.cpu.clone(), c);

    let mut g = B(vec![]);
    for (id, name, driver, pdev, vram) in &hw.gpus {
        g.head(name.as_str());
        g.add("Driver", driver.clone());
        g.add("Video memory", (*vram > 0.0).then(|| fmt::bytes(*vram)));
        g.add("PCI address", pdev.clone());
        let d = format!("/sys/bus/pci/devices/{pdev}");
        g.add("Board maker", read(format!("{d}/subsystem_vendor")).and_then(|v| pci_name(&v, "0xffff")).map(|v| v.0));
        g.add("PCI Express link", read(format!("{d}/current_link_speed")).zip(read(format!("{d}/current_link_width"))).map(|(s, w)| format!("{} ×{w}", s.replace(" PCIe", ""))));
        g.add("VBIOS", read(format!("{d}/vbios_version")));
        g.add("Power limit", m.info(&format!("{id}.power")).and_then(|i| i.max).map(|w| format!("{w:.0} W")));
    }
    push("Graphics", "gpu", hw.gpus.iter().map(|g| g.1.clone()).collect::<Vec<_>>().join(", "), g.0);

    let mut b = B(vec![]);
    let d = |n: &str| read(format!("/sys/class/dmi/id/{n}"));
    b.add("Manufacturer", d("board_vendor"));
    b.add("Model", d("board_name"));
    b.add("Version", d("board_version").filter(|v| v != "x.x"));
    b.add("System", d("sys_vendor").zip(d("product_name")).map(|(a, b)| format!("{a} {b}")));
    b.add("Firmware", d("bios_vendor").zip(d("bios_version")).map(|(a, b)| format!("{a} {b}")));
    b.add("Firmware date", d("bios_date"));
    push("Motherboard", "board", find(&b.0, "Model"), b.0);

    let mods = memory_rows();
    let total = m.info("mem.usage").map(|i| i.device.clone()).unwrap_or_default();
    push("Memory", "memory", total, if mods.is_empty() { vec![("Modules".into(), "The firmware does not describe the installed modules".into())] } else { mods });

    let mut b = B(vec![]);
    for (dev, model, ..) in &hw.disks {
        b.head(model.as_str());
        b.0.extend(disk_rows(dev));
        b.add("SMART health", m.latest(&format!("disk.{dev}.smart")).map(|h| if h > 0.0 { "Passed" } else { "Warning reported by the drive" }.to_string()));
    }
    push("Storage", "disk", format!("{} drives", hw.disks.len()), b.0);

    let mut b = B(vec![]);
    let mut n = 0;
    for c in ls("/sys/class/drm").iter().filter(|c| c.contains('-')) {
        let d = format!("/sys/class/drm/{c}");
        if read(format!("{d}/status")).as_deref() != Some("connected") {
            continue;
        }
        n += 1;
        let port = c.split_once('-').map_or(c.as_str(), |x| x.1);
        let e = std::fs::read(format!("{d}/edid")).ok().and_then(|e| edid(&e));
        b.head(e.as_ref().map(|e| e.0.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Display".into()));
        b.add("Connected to", port.to_string());
        if let Some((_, r, s)) = e {
            b.add("Native resolution", r);
            b.add("Size", s);
        }
    }
    push("Displays", "display", format!("{n} connected"), b.0);

    let mut b = B(vec![]);
    for (name, desc, physical) in &hw.nets {
        if *physical {
            b.head(desc.as_str());
            b.add("Interface", name.clone());
            b.0.extend(net_rows(name));
        }
    }
    push("Network adapters", "network", format!("{} adapters", hw.nets.iter().filter(|n| n.2).count()), b.0);

    let mut b = B(vec![]);
    let mut n = 0;
    for u in ls("/sys/bus/usb/devices").iter().filter(|u| !u.contains(':')) {
        let d = format!("/sys/bus/usb/devices/{u}");
        // Class 9 is a hub.
        if read(format!("{d}/bDeviceClass")).as_deref() == Some("09") {
            continue;
        }
        let g = |f: &str| read(format!("{d}/{f}")).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let Some(name) = g("product").or_else(|| g("idVendor").zip(g("idProduct")).map(|(v, p)| format!("USB device {v}:{p}"))) else { continue };
        n += 1;
        b.head(name);
        b.add("Manufacturer", g("manufacturer"));
        b.add("Speed", g("speed").map(|s| format!("{s} Mbps")));
        b.add("USB version", g("version"));
        b.add("Port", u.clone());
    }
    push("USB devices", "usb", format!("{n} devices"), b.0);

    let mut b = B(vec![]);
    let cards = read("/proc/asound/cards").unwrap_or_default();
    let mut n = 0;
    for l in cards.lines().filter(|l| l.contains("]: ")) {
        let (_, r) = l.split_once("]: ").unwrap();
        let (drv, name) = r.split_once(" - ").unwrap_or(("", r));
        n += 1;
        b.head(name.trim());
        b.add("Driver", drv.to_string());
        let id = l.split_whitespace().next().unwrap_or("0");
        b.add("Codec", ls(format!("/proc/asound/card{id}")).iter().find(|f| f.starts_with("codec#")).and_then(|f| read(format!("/proc/asound/card{id}/{f}"))).and_then(|t| Some(t.lines().next()?.trim_start_matches("Codec: ").to_string())));
    }
    push("Audio", "audio", format!("{n} devices"), b.0);

    let mut b = B(vec![]);
    for p in ls("/sys/class/power_supply") {
        let d = format!("/sys/class/power_supply/{p}");
        let g = |f: &str| read(format!("{d}/{f}"));
        if g("type").as_deref() != Some("Battery") {
            continue;
        }
        b.head(g("model_name").unwrap_or_else(|| p.clone()));
        b.add("Manufacturer", g("manufacturer"));
        b.add("Charge", g("capacity").map(|c| format!("{c}%")));
        b.add("Status", g("status"));
        b.add("Technology", g("technology"));
        b.add("Charge cycles", g("cycle_count").filter(|c| c != "0"));
        let full = num(format!("{d}/energy_full")).zip(num(format!("{d}/energy_full_design")));
        b.add("Health", full.filter(|x| x.1 > 0.0).map(|(a, z)| format!("{:.0}% of original capacity", a / z * 100.0)));
    }
    let found = b.0.iter().filter(|r| r.1.is_empty()).map(|r| r.0.clone()).collect::<Vec<_>>().join(", ");
    if b.0.is_empty() {
        b.add("Battery", "No battery was found".to_string());
    }
    push("Battery", "battery", if found.is_empty() { "None".into() } else { found }, b.0);

    let mut b = B(vec![]);
    let chips = sensors::hwmons();
    for i in m.infos().iter().filter(|i| i.id.starts_with("sensor.") && i.missing.is_none()) {
        b.add(&i.name, m.latest(&i.id).map(|v| fmt::plain(v, i.unit)));
    }
    push("Sensors", "sensor", format!("{} sensor chips", chips.len()), b.0);

    let o = os_rows();
    push("Operating system", "system", find(&o, "Distribution"), o);
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn edid_block() {
        let mut b = vec![0u8; 128];
        b[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
        (b[21], b[22]) = (60, 34);
        b[54..62].copy_from_slice(&[1, 1, 0x00, 0, 0xA0, 0xA0, 0, 0x50]);
        b[75] = 0xfc;
        b[77..81].copy_from_slice(b"Mon\n");
        let (n, r, s) = super::edid(&b).unwrap();
        assert_eq!((n.as_str(), r.as_str(), s.as_str()), ("Mon", "2560 × 1440", "27.2 inches"));
        assert!(super::edid(&[0; 20]).is_none());
    }
}
