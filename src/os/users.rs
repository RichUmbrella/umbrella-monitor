//! Logged-in sessions from systemd-logind.
use std::collections::HashMap;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

#[derive(Clone, Default, PartialEq)]
pub struct Session {
    pub uid: u32,
    pub user: String,
    pub kind: String,
    pub state: String,
    pub seat: String,
    pub since: f64,
    pub remote: String,
}

pub fn sessions() -> Vec<Session> {
    let Ok(bus) = zbus::blocking::Connection::system() else { return vec![] };
    let d = "org.freedesktop.login1";
    let list: Vec<(String, u32, String, String, OwnedObjectPath)> = bus
        .call_method(Some(d), "/org/freedesktop/login1", Some("org.freedesktop.login1.Manager"), "ListSessions", &())
        .ok()
        .and_then(|r| r.body().deserialize().ok())
        .unwrap_or_default();
    list.into_iter()
        .filter_map(|(_, uid, user, seat, path)| {
            let r = bus.call_method(Some(d), &path, Some("org.freedesktop.DBus.Properties"), "GetAll", &("org.freedesktop.login1.Session",)).ok()?;
            let p: HashMap<String, OwnedValue> = r.body().deserialize().ok()?;
            let s = |k: &str| p.get(k).and_then(|v| v.downcast_ref::<String>().ok()).unwrap_or_default();
            // "manager" sessions belong to background services, not to a person at a screen.
            if s("Class").starts_with("manager") {
                return None;
            }
            let since = p.get("Timestamp").and_then(|v| v.downcast_ref::<u64>().ok()).unwrap_or(0) as f64 / 1e6;
            Some(Session { uid, user, kind: s("Type"), state: s("State"), seat, since, remote: s("RemoteHost") })
        })
        .collect()
}

/// Account name for a uid.
pub fn name(uid: u32) -> String {
    let mut buf = vec![0 as libc::c_char; 4096];
    // SAFETY: getpwuid_r writes only into the buffers handed to it.
    unsafe {
        let mut pw: libc::passwd = std::mem::zeroed();
        let mut res = std::ptr::null_mut();
        if libc::getpwuid_r(uid, &mut pw, buf.as_mut_ptr(), buf.len(), &mut res) == 0 && !res.is_null() {
            return std::ffi::CStr::from_ptr(pw.pw_name).to_string_lossy().into_owned();
        }
    }
    uid.to_string()
}
