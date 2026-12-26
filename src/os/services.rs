//! systemd services over D-Bus. Changes use systemd's own Polkit prompt.
use std::collections::HashMap;
use zbus::blocking::{Connection, Proxy};
use zbus::proxy::MethodFlags;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

#[derive(Clone, Default, PartialEq)]
pub struct Service {
    pub name: String,
    pub desc: String,
    /// active, inactive, failed, activating...
    pub state: String,
    pub sub: String,
    /// enabled, disabled, static, masked...
    pub enabled: String,
    pub user: bool,
}

fn manager(user: bool) -> Result<Proxy<'static>, String> {
    let c = if user { Connection::session() } else { Connection::system() }.map_err(|e| e.to_string())?;
    Proxy::new(&c, "org.freedesktop.systemd1", "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager").map_err(|e| e.to_string())
}

type Unit = (String, String, String, String, String, String, OwnedObjectPath, u32, String, OwnedObjectPath);

pub fn list() -> Result<Vec<Service>, String> {
    let mut out = one(false)?;
    out.extend(one(true).unwrap_or_default());
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}

fn one(user: bool) -> Result<Vec<Service>, String> {
    let m = manager(user)?;
    let units: Vec<Unit> = m.call("ListUnits", &()).map_err(|_| "This system does not use systemd, so its services cannot be shown.".to_string())?;
    let files: Vec<(String, String)> = m.call("ListUnitFiles", &()).map_err(|e| e.to_string())?;
    let mut enabled: HashMap<String, String> = files
        .into_iter()
        .filter_map(|(p, s)| Some((p.rsplit('/').next()?.strip_suffix(".service")?.to_string(), s)))
        .collect();
    let mut v: Vec<Service> = units
        .into_iter()
        .filter(|u| u.2 != "not-found")
        .filter_map(|u| {
            let name = u.0.strip_suffix(".service")?.to_string();
            let en = enabled.remove(&name).unwrap_or_default();
            Some(Service { enabled: en, name, desc: u.1, state: u.3, sub: u.4, user })
        })
        .collect();
    // Installed but not loaded. Templates ("name@") cannot be started by themselves.
    v.extend(enabled.into_iter().filter(|(n, _)| !n.ends_with('@')).map(|(name, enabled)| Service { name, enabled, state: "inactive".into(), sub: "dead".into(), user, ..Default::default() }));
    Ok(v)
}

/// op: start, stop, restart, enable or disable.
pub fn act(name: &str, user: bool, op: &str) -> Result<(), String> {
    let m = manager(user)?;
    let unit = format!("{name}.service");
    let f = MethodFlags::AllowInteractiveAuth.into();
    let nice = |e: zbus::Error| match &e {
        zbus::Error::MethodError(n, msg, _) => {
            if n.contains("InteractiveAuthorizationRequired") || n.contains("AccessDenied") || n.contains("NotAuthorized") {
                "Permission was not granted.".to_string()
            } else {
                msg.clone().unwrap_or_else(|| n.to_string())
            }
        }
        _ => e.to_string(),
    };
    match op {
        "enable" => {
            m.call_with_flags::<_, _, (bool, Vec<(String, String, String)>)>("EnableUnitFiles", f, &(vec![unit], false, false)).map_err(nice)?;
            m.call::<_, _, ()>("Reload", &()).ok();
        }
        "disable" => {
            m.call_with_flags::<_, _, Vec<(String, String, String)>>("DisableUnitFiles", f, &(vec![unit], false)).map_err(nice)?;
            m.call::<_, _, ()>("Reload", &()).ok();
        }
        _ => {
            let method = match op {
                "start" => "StartUnit",
                "stop" => "StopUnit",
                _ => "RestartUnit",
            };
            m.call_with_flags::<_, _, OwnedObjectPath>(method, f, &(unit, "replace")).map_err(nice)?;
        }
    }
    Ok(())
}

pub fn details(name: &str, user: bool) -> Vec<(String, String)> {
    let mut out = vec![];
    let Ok(m) = manager(user) else { return out };
    let Ok(path) = m.call::<_, _, OwnedObjectPath>("LoadUnit", &format!("{name}.service")) else { return out };
    let get = |iface: &str| -> HashMap<String, OwnedValue> {
        m.connection()
            .call_method(Some("org.freedesktop.systemd1"), &path, Some("org.freedesktop.DBus.Properties"), "GetAll", &(iface,))
            .ok()
            .and_then(|r| r.body().deserialize().ok())
            .unwrap_or_default()
    };
    let (u, s) = (get("org.freedesktop.systemd1.Unit"), get("org.freedesktop.systemd1.Service"));
    let st = |m: &HashMap<String, OwnedValue>, k: &str| m.get(k).and_then(|v| v.downcast_ref::<String>().ok()).filter(|s| !s.is_empty());
    let n64 = |m: &HashMap<String, OwnedValue>, k: &str| m.get(k).and_then(|v| v.downcast_ref::<u64>().ok()).filter(|n| *n > 0 && *n != u64::MAX);
    let mut add = |k: &str, v: Option<String>| out.extend(v.map(|v| (k.to_string(), v)));
    add("Description", st(&u, "Description"));
    add("State", st(&u, "ActiveState").zip(st(&u, "SubState")).map(|(a, b)| format!("{a} ({b})")));
    add("Runs as", Some(st(&s, "User").unwrap_or_else(|| if user { "you".into() } else { "root".into() })));
    add("Main process", s.get("MainPID").and_then(|v| v.downcast_ref::<u32>().ok()).filter(|p| *p > 0).map(|p| p.to_string()));
    add("Memory", n64(&s, "MemoryCurrent").map(|b| crate::fmt::bytes(b as f64)));
    add("Active since", n64(&u, "ActiveEnterTimestamp").map(|t| crate::fmt::datetime(t as f64 / 1e6)));
    add("Result", st(&s, "Result"));
    add("Unit file", st(&u, "FragmentPath"));
    out
}

pub fn logs(name: &str, user: bool) -> String {
    let mut c = std::process::Command::new("journalctl");
    if user {
        c.arg("--user");
    }
    let unit = format!("--unit={name}.service");
    match c.args([unit.as_str(), "--lines=200", "--no-pager", "--quiet", "--output=short"]).output() {
        Ok(o) if !o.stdout.is_empty() => String::from_utf8_lossy(&o.stdout).into_owned(),
        Ok(_) => "There are no log entries you are allowed to read for this service.".into(),
        Err(e) => format!("The system log could not be read: {e}"),
    }
}
