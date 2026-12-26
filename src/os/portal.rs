//! File dialogs through the desktop portal, so they look native on every desktop.
use std::collections::HashMap;
use std::path::PathBuf;
use zbus::zvariant::{OwnedValue, Value};

/// Ask for a file. `save` holds the suggested name when saving. Ok(None) means cancelled.
pub fn pick(title: &str, save: Option<&str>, ext: &str) -> Result<Option<PathBuf>, String> {
    let err = |e: zbus::Error| format!("The file dialog could not be opened: {e}");
    let bus = zbus::blocking::Connection::session().map_err(err)?;
    let token = format!("umbrella{}_{}", std::process::id(), crate::sys::sampler::now() as u64);
    let sender = bus.unique_name().map(|n| n.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
    let path = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
    // Listen before asking, so a fast answer is not missed.
    let req = zbus::blocking::Proxy::new(&bus, "org.freedesktop.portal.Desktop", path, "org.freedesktop.portal.Request").map_err(err)?;
    let mut answers = req.receive_signal("Response").map_err(err)?;
    let mut o: HashMap<&str, Value> = HashMap::new();
    o.insert("handle_token", token.as_str().into());
    let pat = format!("*.{ext}");
    let filter: Vec<(&str, Vec<(u32, &str)>)> = vec![(ext, vec![(0, pat.as_str())])];
    o.insert("filters", Value::from(filter));
    let method = if let Some(n) = save {
        o.insert("current_name", n.into());
        "SaveFile"
    } else {
        "OpenFile"
    };
    bus.call_method(Some("org.freedesktop.portal.Desktop"), "/org/freedesktop/portal/desktop", Some("org.freedesktop.portal.FileChooser"), method, &("", title, o)).map_err(err)?;
    let msg = answers.next().ok_or("The file dialog closed unexpectedly.")?;
    let (code, r): (u32, HashMap<String, OwnedValue>) = msg.body().deserialize().map_err(err)?;
    if code != 0 {
        return Ok(None);
    }
    let uris: Vec<String> = r.get("uris").and_then(|v| v.try_clone().ok()).and_then(|v| v.try_into().ok()).unwrap_or_default();
    Ok(uris.first().and_then(|u| u.strip_prefix("file://")).map(|p| PathBuf::from(unescape(p))))
}

fn unescape(s: &str) -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt;
    let b = s.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    std::ffi::OsString::from_vec(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn uris() {
        assert_eq!(super::unescape("/a%20b/%C3%A9%"), "/a b/é%");
    }
}
