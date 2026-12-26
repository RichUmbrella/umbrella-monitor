//! Actions on processes. Nothing here goes through a shell: programs are started with an
//! argument list, and every pid is checked against the process start time first.
use crate::sys::procs::{start_time, Proc};
use std::process::{Command, Stdio};

pub type Res = Result<(), String>;

pub enum Guard {
    /// Never allowed.
    Blocked(&'static str),
    /// Allowed after a warning that names the consequence.
    Warn(&'static str),
    None,
}

pub fn guard(p: &Proc) -> Guard {
    if p.pid == 1 {
        return Guard::Blocked("This is the system manager. Linux cannot run without it.");
    }
    if p.kernel {
        return Guard::Blocked("This is part of the Linux kernel and cannot be stopped.");
    }
    if p.pid == std::process::id() as i32 {
        return Guard::Blocked("This is Umbrella Monitor. Use Exit in the tray menu to close it.");
    }
    match &*p.name {
        "kwin_wayland" | "kwin_x11" | "kwin_wayland_wrapper" | "gnome-shell" | "Xorg" | "Xwayland" | "startplasma-wayland" | "sway" | "Hyprland" | "ksmserver" | "plasma_session" | "sddm" | "sddm-helper" | "gdm" | "systemd-logind" => {
            Guard::Warn("Your desktop session depends on it. Stopping it can log you out and lose unsaved work.")
        }
        "systemd" | "dbus-broker" | "dbus-broker-launch" | "dbus-daemon" | "systemd-udevd" | "systemd-journald" | "polkitd" | "NetworkManager" => {
            Guard::Warn("Other programs depend on this system service. Stopping it can make the system unstable.")
        }
        "plasmashell" => Guard::Warn("This draws your panel and desktop. They will disappear until it restarts."),
        _ => Guard::None,
    }
}

fn same(pid: i32, start: u64) -> Res {
    match start_time(pid) {
        Some(s) if s == start => Ok(()),
        _ => Err("The process has already ended.".into()),
    }
}

pub fn alive(pid: i32, start: u64) -> bool {
    start_time(pid) == Some(start)
}

fn os_err(e: std::io::Error) -> String {
    match e.raw_os_error() {
        Some(libc::ESRCH) => "The process has already ended.".into(),
        _ => e.to_string(),
    }
}

/// Send a signal; asks for the administrator password only when Linux refuses.
pub fn signal(pid: i32, start: u64, sig: i32) -> Res {
    // SAFETY: plain system calls. The pidfd pins the process, so once the start time matches
    // the signal cannot reach a different process that got the same pid.
    let denied = unsafe {
        let fd = libc::syscall(libc::SYS_pidfd_open, pid, 0) as i32;
        if fd < 0 {
            return Err(os_err(std::io::Error::last_os_error()));
        }
        let r = same(pid, start).and_then(|_| {
            if libc::syscall(libc::SYS_pidfd_send_signal, fd, sig, std::ptr::null::<libc::siginfo_t>(), 0) == 0 {
                return Ok(false);
            }
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::EPERM) { Ok(true) } else { Err(os_err(e)) }
        });
        libc::close(fd);
        r?
    };
    if denied {
        same(pid, start)?;
        return admin("/usr/bin/kill", &["-s".into(), sig.to_string(), "--".into(), pid.to_string()]);
    }
    Ok(())
}

pub fn set_nice(pid: i32, start: u64, nice: i32) -> Res {
    same(pid, start)?;
    let mut denied = false;
    for t in tasks(pid) {
        // SAFETY: plain system call.
        if unsafe { libc::setpriority(libc::PRIO_PROCESS, t as libc::id_t, nice) } != 0 {
            let e = std::io::Error::last_os_error();
            match e.raw_os_error() {
                Some(libc::EPERM) | Some(libc::EACCES) => denied = true,
                Some(libc::ESRCH) => {}
                _ => return Err(e.to_string()),
            }
        }
    }
    if denied {
        same(pid, start)?;
        return admin("/usr/bin/renice", &["-n".into(), nice.to_string(), "-p".into(), pid.to_string()]);
    }
    Ok(())
}

fn tasks(pid: i32) -> Vec<i32> {
    let v: Vec<i32> = crate::sys::ls(format!("/proc/{pid}/task")).iter().filter_map(|t| t.parse().ok()).collect();
    if v.is_empty() { vec![pid] } else { v }
}

pub fn affinity(pid: i32, threads: usize) -> Option<Vec<bool>> {
    // SAFETY: the set is plain data that the kernel fills in.
    unsafe {
        let mut s: libc::cpu_set_t = std::mem::zeroed();
        if libc::sched_getaffinity(pid, std::mem::size_of_val(&s), &mut s) != 0 {
            return None;
        }
        Some((0..threads).map(|i| libc::CPU_ISSET(i, &s)).collect())
    }
}

pub fn set_affinity(pid: i32, start: u64, cpus: &[bool]) -> Res {
    if !cpus.iter().any(|c| *c) {
        return Err("Choose at least one processor thread.".into());
    }
    same(pid, start)?;
    let mut denied = false;
    // SAFETY: as above.
    unsafe {
        let mut s: libc::cpu_set_t = std::mem::zeroed();
        for (i, _) in cpus.iter().enumerate().filter(|(_, c)| **c) {
            libc::CPU_SET(i, &mut s);
        }
        for t in tasks(pid) {
            if libc::sched_setaffinity(t, std::mem::size_of_val(&s), &s) != 0 {
                let e = std::io::Error::last_os_error();
                match e.raw_os_error() {
                    Some(libc::EPERM) => denied = true,
                    Some(libc::ESRCH) => {}
                    _ => return Err(e.to_string()),
                }
            }
        }
    }
    if denied {
        same(pid, start)?;
        let list: Vec<String> = cpus.iter().enumerate().filter(|(_, c)| **c).map(|(i, _)| i.to_string()).collect();
        return admin("/usr/bin/taskset", &["-a".into(), "-c".into(), "-p".into(), list.join(","), pid.to_string()]);
    }
    Ok(())
}

/// Run one fixed system tool as administrator. Polkit shows the password prompt.
fn admin(tool: &str, args: &[String]) -> Res {
    let out = Command::new("pkexec").arg(tool).args(args).stdin(Stdio::null()).output().map_err(|e| format!("Could not ask for permission: {e}"))?;
    match out.status.code() {
        Some(0) => Ok(()),
        Some(126) | Some(127) => Err("Permission was not granted.".into()),
        _ => {
            let e = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if e.is_empty() { "The system refused the change.".into() } else { e })
        }
    }
}

/// Split a command line into words, honouring quotes and backslashes. No expansion happens.
pub fn split(s: &str) -> Result<Vec<String>, String> {
    let (mut out, mut cur, mut open, mut quote) = (vec![], String::new(), false, None);
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('\''), c) => cur.push(c),
            (_, '\\') => cur.push(it.next().ok_or("The command ends with a backslash.")?),
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                open = true;
            }
            (None, c) if c.is_whitespace() => {
                if open || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                open = false;
            }
            (None, c) => cur.push(c),
        }
    }
    if quote.is_some() {
        return Err("A quotation mark is not closed.".into());
    }
    if open || !cur.is_empty() {
        out.push(cur);
    }
    Ok(out)
}

/// Start a program on its own, so it keeps running after Umbrella Monitor closes.
pub fn run(cmd: &str, admin: bool) -> Res {
    let words = split(cmd)?;
    let Some((prog, args)) = words.split_first() else { return Err("Enter the name of a program.".into()) };
    let prog = match prog.strip_prefix("~/") {
        Some(r) => super::home().join(r).to_string_lossy().into_owned(),
        None => prog.clone(),
    };
    let mut c = if admin {
        let mut c = Command::new("pkexec");
        c.arg(&prog);
        c
    } else {
        Command::new(&prog)
    };
    use std::os::unix::process::CommandExt;
    let child = c.args(args).current_dir(super::home()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn();
    match child {
        Ok(mut ch) => {
            // Collect the exit status so it does not linger as a zombie.
            let _ = std::thread::Builder::new().stack_size(64 << 10).spawn(move || ch.wait());
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(format!("\"{prog}\" was not found. Check the spelling.")),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Err(format!("\"{prog}\" is not a program that can be run.")),
        Err(e) => Err(e.to_string()),
    }
}

/// Show a file selected in the file manager.
pub fn reveal(path: &str) -> Res {
    let path = path.trim_end_matches(" (deleted)");
    let uri = format!("file://{}", path.bytes().map(|b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>());
    let bus = zbus::blocking::Connection::session().map_err(|e| e.to_string())?;
    bus.call_method(Some("org.freedesktop.FileManager1"), "/org/freedesktop/FileManager1", Some("org.freedesktop.FileManager1"), "ShowItems", &(vec![uri], ""))
        .map(|_| ())
        .map_err(|e| format!("The file manager did not answer: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn splits_like_a_shell_without_running_one() {
        assert_eq!(split(r#"a "b c" d\ e 'f"g' "" $(x);y"#).unwrap(), ["a", "b c", "d e", "f\"g", "", "$(x);y"]);
        assert!(split("a 'b").is_err());
    }
    #[test]
    fn signals_only_the_right_process() {
        let mut c = Command::new("sleep").arg("60").spawn().unwrap();
        let pid = c.id() as i32;
        let start = start_time(pid).unwrap();
        assert!(signal(pid, start + 1, libc::SIGKILL).is_err(), "a reused pid must be refused");
        assert!(alive(pid, start));
        let state = || crate::sys::read(format!("/proc/{pid}/stat")).unwrap().rsplit(')').next().unwrap().trim().chars().next().unwrap();
        signal(pid, start, libc::SIGSTOP).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert_eq!(state(), 'T');
        signal(pid, start, libc::SIGCONT).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert_eq!(state(), 'S');
        set_nice(pid, start, 7).unwrap();
        let mut one = vec![false; affinity(pid, 2).unwrap().len()];
        one[0] = true;
        set_affinity(pid, start, &one).unwrap();
        assert_eq!(affinity(pid, 2).unwrap(), one);
        signal(pid, start, libc::SIGTERM).unwrap();
        c.wait().unwrap();
        assert!(signal(pid, start, libc::SIGTERM).is_err());
    }
}
