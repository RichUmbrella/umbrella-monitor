use super::*;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

pub struct Iface {
    pub name: String,
    pub desc: String,
    pub physical: bool,
    rx: Counter,
    tx: Counter,
}

pub struct Net {
    pub list: Vec<Iface>,
    total: (Counter, Counter),
    tcp: Option<(f64, f64)>,
    ping: Arc<Ping>,
}

/// Latency probe. Off until the user enters a host to measure.
#[derive(Default)]
struct Ping {
    host: Mutex<String>,
    /// f32 bits: milliseconds, NaN when there is no answer.
    ms: AtomicU32,
    loss: AtomicU32,
}

fn dev_stats() -> Vec<(String, f64, f64)> {
    read("/proc/net/dev").unwrap_or_default().lines().skip(2).filter_map(parse).collect()
}

fn parse(l: &str) -> Option<(String, f64, f64)> {
    let (n, r) = l.split_once(':')?;
    let v: Vec<f64> = r.split_ascii_whitespace().filter_map(|x| x.parse().ok()).collect();
    Some((n.trim().into(), *v.first()?, *v.get(8)?))
}

/// (segments sent, segments retransmitted)
fn tcp() -> Option<(f64, f64)> {
    let s = read("/proc/net/snmp")?;
    let mut l = s.lines().filter(|l| l.starts_with("Tcp:"));
    let (h, v) = (l.next()?, l.next()?);
    let get = |k: &str| h.split(' ').zip(v.split(' ')).find(|(n, _)| *n == k)?.1.parse().ok();
    Some((get("OutSegs")?, get("RetransSegs")?))
}

/// IP addresses per interface.
pub fn addresses() -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    // SAFETY: getifaddrs hands us a linked list that stays valid until freeifaddrs.
    unsafe {
        let mut p: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut p) != 0 {
            return out;
        }
        let mut c = p;
        while !c.is_null() {
            let a = &*c;
            c = a.ifa_next;
            if a.ifa_addr.is_null() {
                continue;
            }
            let ip = match (*a.ifa_addr).sa_family as i32 {
                libc::AF_INET => std::net::Ipv4Addr::from(u32::from_be((*(a.ifa_addr as *const libc::sockaddr_in)).sin_addr.s_addr)).to_string(),
                libc::AF_INET6 => std::net::Ipv6Addr::from((*(a.ifa_addr as *const libc::sockaddr_in6)).sin6_addr.s6_addr).to_string(),
                _ => continue,
            };
            let n = std::ffi::CStr::from_ptr(a.ifa_name).to_string_lossy().into_owned();
            out.entry(n).or_default().push(ip);
        }
        libc::freeifaddrs(p);
    }
    out
}

fn describe(n: &str) -> String {
    let d = format!("/sys/class/net/{n}/device");
    if let (Some(v), Some(p)) = (read(format!("{d}/vendor")), read(format!("{d}/device"))) {
        if let Some((_, name)) = pci_name(&v, &p) {
            return name;
        }
    }
    // USB adapters: the interface sits below the device that carries the names.
    let usb = std::fs::canonicalize(&d).ok().and_then(|p| p.parent().map(|p| p.to_path_buf()));
    if let Some(p) = usb.and_then(|p| read(p.join("product"))) {
        return p;
    }
    if Path::new(&format!("/sys/class/net/{n}/wireless")).exists() { "Wi-Fi adapter".into() } else { "Network adapter".into() }
}

impl Net {
    pub fn new(m: &mut Metrics) -> Self {
        let c = Cat::Network;
        m.add("net.down", "Download speed", "All adapters", c, Unit::NetRate, None);
        m.add("net.up", "Upload speed", "All adapters", c, Unit::NetRate, None);
        m.add("net.rxtotal", "Data received since startup", "All adapters", c, Unit::Bytes, None);
        m.add("net.txtotal", "Data sent since startup", "All adapters", c, Unit::Bytes, None);
        m.add("net.retrans", "Packet loss (TCP segments resent)", "All adapters", c, Unit::Percent, Some(100.0));
        m.missing("net.ping", "Latency", "Latency monitor", c, Unit::Ms, "Enter a host in Settings, Monitoring to measure latency");
        m.missing("net.loss", "Packet loss to latency host", "Latency monitor", c, Unit::Percent, "Enter a host in Settings, Monitoring to measure latency");
        let ping = Arc::new(Ping { ms: AtomicU32::new(f32::NAN.to_bits()), loss: AtomicU32::new(f32::NAN.to_bits()), ..Default::default() });
        Net { list: vec![], total: Default::default(), tcp: None, ping }
    }

    pub fn set_ping(&mut self, m: &mut Metrics, host: &str) {
        let mut h = self.ping.host.lock().unwrap();
        let start = h.is_empty() && !host.is_empty();
        if *h == host {
            return;
        }
        *h = host.into();
        self.ping.ms.store(f32::NAN.to_bits(), Ordering::Relaxed);
        self.ping.loss.store(f32::NAN.to_bits(), Ordering::Relaxed);
        if host.is_empty() {
            let why = "Enter a host in Settings, Monitoring to measure latency";
            m.missing("net.ping", "Latency", "Latency monitor", Cat::Network, Unit::Ms, why);
            m.missing("net.loss", "Packet loss to latency host", "Latency monitor", Cat::Network, Unit::Percent, why);
        } else {
            m.add("net.ping", "Latency", host, Cat::Network, Unit::Ms, None);
            m.add("net.loss", "Packet loss to latency host", host, Cat::Network, Unit::Percent, Some(100.0));
        }
        if start {
            let p = self.ping.clone();
            let _ = std::thread::Builder::new().name("ping".into()).stack_size(256 << 10).spawn(move || pinger(&p));
        }
    }

    pub fn sample(&mut self, m: &mut Metrics, dt: f64) {
        let (mut rx, mut tx) = (0.0, 0.0);
        let now = dev_stats();
        for i in self.list.iter().filter(|i| !now.iter().any(|n| n.0 == i.name)) {
            for k in ["down", "up"] {
                m.set(&format!("net.{}.{k}", i.name), None);
            }
        }
        self.list.retain(|i| now.iter().any(|n| n.0 == i.name));
        for (n, r, t) in &now {
            if n == "lo" {
                continue;
            }
            if !self.list.iter().any(|i| i.name == *n) {
                let physical = Path::new(&format!("/sys/class/net/{n}/device")).exists();
                let desc = if physical { describe(n) } else { "Virtual adapter".into() };
                m.add(&format!("net.{n}.down"), &format!("Download on {n}"), &desc, Cat::Network, Unit::NetRate, None);
                m.add(&format!("net.{n}.up"), &format!("Upload on {n}"), &desc, Cat::Network, Unit::NetRate, None);
                self.list.push(Iface { name: n.clone(), desc, physical, rx: Counter::default(), tx: Counter::default() });
            }
            let i = self.list.iter_mut().find(|i| i.name == *n).unwrap();
            m.set(&format!("net.{n}.down"), i.rx.rate(*r, dt));
            m.set(&format!("net.{n}.up"), i.tx.rate(*t, dt));
            // VPN and container traffic also passes through a physical adapter; count it once.
            if i.physical {
                rx += r;
                tx += t;
            }
        }
        m.set("net.down", self.total.0.rate(rx, dt));
        m.set("net.up", self.total.1.rate(tx, dt));
        m.set("net.rxtotal", Some(rx));
        m.set("net.txtotal", Some(tx));
        let t = tcp();
        if let (Some(a), Some(b)) = (self.tcp, t) {
            let sent = b.0 - a.0;
            m.set("net.retrans", Some(if sent > 0.0 { ((b.1 - a.1) / sent * 100.0).clamp(0.0, 100.0) } else { 0.0 }));
        }
        self.tcp = t;
        let f = |a: &AtomicU32| Some(f32::from_bits(a.load(Ordering::Relaxed)) as f64);
        m.set("net.ping", f(&self.ping.ms));
        m.set("net.loss", f(&self.ping.loss));
    }
}

fn pinger(p: &Ping) {
    let mut results = std::collections::VecDeque::new();
    let mut last = String::new();
    let mut addr = None;
    let mut seq = 0u16;
    loop {
        let host = p.host.lock().unwrap().clone();
        if host.is_empty() {
            return;
        }
        if host != last || addr.is_none() {
            use std::net::ToSocketAddrs;
            addr = (host.as_str(), 0).to_socket_addrs().ok().and_then(|mut a| a.find(|a| a.is_ipv4()));
            results.clear();
            last = host;
        }
        seq = seq.wrapping_add(1);
        let ms = addr.and_then(|a| echo(a, seq));
        results.push_back(ms.is_some());
        if results.len() > 60 {
            results.pop_front();
        }
        let lost = results.iter().filter(|r| !**r).count() as f32 / results.len() as f32 * 100.0;
        p.ms.store(ms.unwrap_or(f32::NAN).to_bits(), Ordering::Relaxed);
        p.loss.store(lost.to_bits(), Ordering::Relaxed);
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}

/// One ICMP echo over an unprivileged datagram socket; returns the round trip in ms.
fn echo(to: std::net::SocketAddr, seq: u16) -> Option<f32> {
    use std::os::fd::FromRawFd;
    // SAFETY: a fresh descriptor whose ownership moves into the UdpSocket.
    let s = unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, libc::IPPROTO_ICMP);
        if fd < 0 {
            return None;
        }
        std::net::UdpSocket::from_raw_fd(fd)
    };
    s.set_read_timeout(Some(std::time::Duration::from_secs(1))).ok()?;
    let mut pkt = [0u8; 16];
    pkt[0] = 8;
    pkt[6..8].copy_from_slice(&seq.to_be_bytes());
    let sum: u32 = pkt.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]]) as u32).sum();
    pkt[2..4].copy_from_slice(&(!((sum & 0xffff) + (sum >> 16)) as u16).to_be_bytes());
    let t = std::time::Instant::now();
    s.send_to(&pkt, to).ok()?;
    let mut buf = [0u8; 64];
    loop {
        let n = s.recv(&mut buf).ok()?;
        if n >= 8 && buf[0] == 0 && buf[6..8] == seq.to_be_bytes() {
            return Some(t.elapsed().as_secs_f32() * 1000.0);
        }
    }
}

/// Bytes (sent, received) per TCP socket inode, from the kernel's sock_diag interface.
pub fn tcp_sockets() -> HashMap<u64, (u64, u64)> {
    let mut out = HashMap::new();
    for fam in [libc::AF_INET, libc::AF_INET6] {
        let _ = diag(fam as u8, &mut out);
    }
    out
}

fn diag(family: u8, out: &mut HashMap<u64, (u64, u64)>) -> Option<()> {
    use std::io::{Read, Write};
    use std::os::fd::FromRawFd;
    // SAFETY: the descriptor is owned by the File from here on.
    let mut f = unsafe {
        let fd = libc::socket(libc::AF_NETLINK, libc::SOCK_RAW | libc::SOCK_CLOEXEC, libc::NETLINK_SOCK_DIAG);
        if fd < 0 {
            return None;
        }
        std::fs::File::from_raw_fd(fd)
    };
    // nlmsghdr (16) + inet_diag_req_v2 (56)
    let mut req = [0u8; 72];
    req[0..4].copy_from_slice(&72u32.to_ne_bytes());
    req[4..6].copy_from_slice(&20u16.to_ne_bytes()); // SOCK_DIAG_BY_FAMILY
    req[6..8].copy_from_slice(&0x301u16.to_ne_bytes()); // REQUEST | DUMP
    req[16] = family;
    req[17] = libc::IPPROTO_TCP as u8;
    req[18] = 1 << 1; // ask for INET_DIAG_INFO
    req[20..24].copy_from_slice(&(1u32 << 1).to_ne_bytes()); // established only
    f.write_all(&req).ok()?;
    let mut buf = vec![0u8; 32 << 10];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        let mut p = 0;
        while p + 16 <= n {
            let len = u32::from_ne_bytes(buf[p..p + 4].try_into().ok()?) as usize;
            let ty = u16::from_ne_bytes(buf[p + 4..p + 6].try_into().ok()?);
            if ty == 3 || ty == 2 || len < 16 || p + len > n {
                return Some(()); // DONE, ERROR or malformed
            }
            if let Some((inode, v)) = diag_msg(&buf[p + 16..p + len]) {
                out.insert(inode, v);
            }
            p += (len + 3) & !3;
        }
    }
}

/// inet_diag_msg is 72 bytes, followed by attributes; type 2 holds struct tcp_info.
fn diag_msg(b: &[u8]) -> Option<(u64, (u64, u64))> {
    let inode = u32::from_ne_bytes(b.get(68..72)?.try_into().ok()?) as u64;
    let mut a = 72;
    while a + 4 <= b.len() {
        let len = u16::from_ne_bytes(b[a..a + 2].try_into().ok()?) as usize;
        let ty = u16::from_ne_bytes(b[a + 2..a + 4].try_into().ok()?);
        if len < 4 || a + len > b.len() {
            return None;
        }
        if ty == 2 {
            let i = &b[a + 4..a + len];
            let g = |o: usize| Some(u64::from_ne_bytes(i.get(o..o + 8)?.try_into().ok()?));
            return Some((inode, (g(120)?, g(128)?)));
        }
        a += (len + 3) & !3;
    }
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn net_dev_line() {
        assert_eq!(super::parse("  eth0: 1000 5 0 0 0 0 0 0 2000 6 0 0 0 0 0 0"), Some(("eth0".into(), 1000.0, 2000.0)));
    }
    #[test]
    fn sock_diag_counts_a_real_transfer() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut a = std::net::TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let mut b = l.accept().unwrap().0;
        a.write_all(&[7; 5000]).unwrap();
        b.read_exact(&mut [0; 5000]).unwrap();
        use std::os::fd::AsRawFd;
        let link = std::fs::read_link(format!("/proc/self/fd/{}", b.as_raw_fd())).unwrap();
        let inode: u64 = link.to_str().unwrap().trim_start_matches("socket:[").trim_end_matches(']').parse().unwrap();
        assert_eq!(super::tcp_sockets()[&inode].1, 5000);
    }
}
