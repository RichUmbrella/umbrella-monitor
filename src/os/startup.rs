//! Desktop autostart entries (~/.config/autostart and /etc/xdg/autostart).
use super::apps::desktop_entry;
use super::*;

#[derive(Clone, PartialEq, Debug)]
pub struct Entry {
    /// File name, e.g. "steam.desktop".
    pub file: String,
    pub name: String,
    pub exec: String,
    pub icon: String,
    pub enabled: bool,
    /// Installed for everybody rather than by this user.
    pub system: bool,
}

fn user_dir() -> PathBuf {
    config_home().join("autostart")
}

fn system_dirs() -> Vec<PathBuf> {
    let d = std::env::var("XDG_CONFIG_DIRS").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/etc/xdg".into());
    d.split(':').map(|d| PathBuf::from(d).join("autostart")).collect()
}

pub fn list() -> Vec<Entry> {
    scan(&user_dir(), &system_dirs(), &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default())
}

fn scan(user: &std::path::Path, system: &[PathBuf], desktop: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = vec![];
    let desks: Vec<&str> = desktop.split(':').collect();
    for (dir, sys) in std::iter::once((user, false)).chain(system.iter().map(|d| (d.as_path(), true))) {
        for file in crate::sys::ls(dir).into_iter().filter(|f| f.ends_with(".desktop")) {
            if let Some(e) = out.iter_mut().find(|e| e.file == file) {
                // The user's copy decides, but the entry still came from the system.
                e.system |= sys;
                continue;
            }
            let Ok(t) = std::fs::read_to_string(dir.join(&file)) else { continue };
            let e = desktop_entry(&t);
            let lists = |k: &str| e.get(k).map(|v| v.split(';').any(|d| desks.contains(&d)));
            // Entries for other desktops never run here.
            if lists("OnlyShowIn") == Some(false) || lists("NotShowIn") == Some(true) {
                continue;
            }
            let off = |k: &str, v: &str| e.get(k).is_some_and(|x| x.eq_ignore_ascii_case(v));
            out.push(Entry {
                name: e.get("Name").map_or_else(|| file.trim_end_matches(".desktop").to_string(), |n| n.to_string()),
                exec: e.get("Exec").unwrap_or(&"").to_string(),
                icon: e.get("Icon").unwrap_or(&"").to_string(),
                enabled: !off("Hidden", "true") && !off("X-GNOME-Autostart-enabled", "false"),
                system: sys,
                file,
            });
        }
    }
    out.sort_by_key(|e| e.name.to_lowercase());
    out
}

/// Switch an entry on or off by writing the user's own copy; system files stay untouched.
pub fn enable(file: &str, on: bool) -> Result<(), String> {
    toggle(&user_dir(), &system_dirs(), file, on)
}

fn toggle(user: &std::path::Path, system: &[PathBuf], file: &str, on: bool) -> Result<(), String> {
    let target = user.join(file);
    let text = std::iter::once(target.clone())
        .chain(system.iter().map(|d| d.join(file)))
        .find_map(|p| std::fs::read_to_string(p).ok())
        .ok_or("The startup entry no longer exists.")?;
    let mut out = String::new();
    let mut main = false;
    for l in text.lines() {
        if main && (l.starts_with("Hidden=") || l.starts_with("X-GNOME-Autostart-enabled=")) {
            continue;
        }
        out.push_str(l);
        out.push('\n');
        if l.starts_with('[') {
            main = l.trim() == "[Desktop Entry]";
            if main {
                out.push_str(&format!("Hidden={}\n", !on));
            }
        }
    }
    write_atomic(&target, out.as_bytes()).map_err(|e| e.to_string())
}

pub fn add(name: &str, exec: &str) -> Result<(), String> {
    let (name, exec) = (name.trim(), exec.trim());
    if name.is_empty() {
        return Err("Enter a name.".into());
    }
    if name.contains('\n') || exec.contains('\n') {
        return Err("The name and command must each be one line.".into());
    }
    let words = super::actions::split(exec)?;
    let prog = words.first().ok_or("Enter a command.")?;
    let found = if prog.contains('/') {
        std::path::Path::new(prog).exists()
    } else {
        std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(prog).exists()))
    };
    if !found {
        return Err(format!("\"{prog}\" was not found."));
    }
    let slug: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let mut path = user_dir().join(format!("{slug}.desktop"));
    let mut n = 2;
    while path.exists() {
        path = user_dir().join(format!("{slug}-{n}.desktop"));
        n += 1;
    }
    let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nX-UmbrellaMonitor-Added=true\n");
    write_atomic(&path, text.as_bytes()).map_err(|e| e.to_string())
}

/// Only entries the user added here may be deleted from here.
pub fn removable(file: &str) -> bool {
    std::fs::read_to_string(user_dir().join(file)).is_ok_and(|t| t.contains("X-UmbrellaMonitor-Added=true"))
}

pub fn remove(file: &str) -> Result<(), String> {
    if !removable(file) {
        return Err("Only entries added in Umbrella Monitor can be removed. Turn this one off instead.".into());
    }
    std::fs::remove_file(user_dir().join(file)).map_err(|e| e.to_string())
}

const SELF: &str = "umbrella-monitor.desktop";

pub fn self_enabled() -> bool {
    list().iter().any(|e| e.file == SELF && e.enabled)
}

pub fn set_self(on: bool, minimized: bool) -> Result<(), String> {
    let path = user_dir().join(SELF);
    if !on {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    // An AppImage runs from a temporary mount; its real location is in APPIMAGE.
    let exe = std::env::var("APPIMAGE").ok().or_else(|| std::env::current_exe().ok().map(|p| p.to_string_lossy().into_owned())).ok_or("The program path is unknown.")?;
    let arg = if minimized { " --minimized" } else { "" };
    let text = format!("[Desktop Entry]\nType=Application\nName=Umbrella Monitor\nIcon=umbrella-monitor\nExec=\"{exe}\"{arg}\n");
    write_atomic(&path, text.as_bytes()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn system_entries_are_overridden_not_edited() {
        let t = std::env::temp_dir().join(format!("um-startup-{}", std::process::id()));
        let (u, s) = (t.join("user"), t.join("sys"));
        std::fs::create_dir_all(&s).unwrap();
        let orig = "[Desktop Entry]\nName=Tool\nExec=tool\n[Desktop Action a]\nHidden=x\n";
        std::fs::write(s.join("tool.desktop"), orig).unwrap();
        std::fs::write(s.join("gnome.desktop"), "[Desktop Entry]\nName=G\nOnlyShowIn=GNOME;\n").unwrap();
        let sys = [s.clone()];
        let l = scan(&u, &sys, "KDE");
        assert_eq!(l.len(), 1);
        assert!(l[0].enabled && l[0].system);
        toggle(&u, &sys, "tool.desktop", false).unwrap();
        assert!(!scan(&u, &sys, "KDE")[0].enabled);
        toggle(&u, &sys, "tool.desktop", true).unwrap();
        let l = scan(&u, &sys, "KDE");
        assert!(l[0].enabled && l[0].system && l.len() == 1);
        assert_eq!(std::fs::read_to_string(s.join("tool.desktop")).unwrap(), orig);
        std::fs::remove_dir_all(t).unwrap();
    }
}
