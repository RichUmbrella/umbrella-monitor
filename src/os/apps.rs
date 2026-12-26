//! Installed applications: names, icons and which processes belong to them.
use super::*;
use crate::sys::procs::Proc;
use std::collections::HashMap;

pub struct App {
    pub name: String,
    pub icon: String,
}

#[derive(Default)]
pub struct Index {
    apps: Vec<App>,
    keys: HashMap<String, usize>,
    icons: HashMap<String, Option<PathBuf>>,
    themes: Vec<PathBuf>,
}

/// Keys of the [Desktop Entry] group, untranslated.
pub fn desktop_entry(text: &str) -> HashMap<&str, &str> {
    text.lines()
        .skip_while(|l| l.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect()
}

/// Program name out of an Exec line, looking through `env` and wrappers' options.
pub fn exec_name(exec: &str) -> Option<String> {
    let w = super::actions::split(exec).ok()?;
    let p = w.iter().find(|w| !w.contains('=') && !w.starts_with('-') && !w.ends_with("/env") && *w != "env")?;
    Some(p.rsplit('/').next()?.to_lowercase())
}

impl Index {
    pub fn load() -> Self {
        let mut ix = Index::default();
        // Weak keys (program names) never replace strong ones (application ids).
        let mut weak = vec![];
        for d in data_dirs() {
            let root = d.join("applications");
            let mut dirs = vec![root.clone()];
            while let Some(dir) = dirs.pop() {
                for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                    let p = f.path();
                    if p.is_dir() {
                        dirs.push(p);
                        continue;
                    }
                    if p.extension().is_none_or(|e| e != "desktop") {
                        continue;
                    }
                    let Ok(t) = std::fs::read_to_string(&p) else { continue };
                    let e = desktop_entry(&t);
                    let (Some(name), Some(icon)) = (e.get("Name"), e.get("Icon")) else { continue };
                    let id = p.strip_prefix(&root).unwrap_or(&p).with_extension("").to_string_lossy().replace('/', "-").to_lowercase();
                    let n = ix.apps.len();
                    ix.apps.push(App { name: name.to_string(), icon: icon.to_string() });
                    ix.keys.entry(id.clone()).or_insert(n);
                    let shown = e.get("NoDisplay") != Some(&"true");
                    if let Some(c) = e.get("StartupWMClass") {
                        weak.push((!shown, c.to_lowercase(), n));
                    }
                    if let Some(x) = e.get("Exec").and_then(|x| exec_name(x)) {
                        // Launchers that start many different things identify nothing.
                        if !["flatpak", "sh", "bash", "python3", "steam", "xdg-open", "snap", "java", "wine"].contains(&x.as_str()) || id == x {
                            weak.push((!shown, x, n));
                        }
                    }
                    if let Some(s) = id.rsplit('.').next().filter(|_| id.contains('.')) {
                        weak.push((true, s.to_string(), n));
                    }
                }
            }
        }
        weak.sort_by_key(|w| w.0);
        for (_, k, n) in weak {
            ix.keys.entry(k).or_insert(n);
        }
        ix.themes = icon_dirs();
        ix
    }

    pub fn find(&self, key: &str) -> Option<&App> {
        self.keys.get(&key.to_lowercase()).map(|&i| &self.apps[i])
    }

    pub fn of(&self, p: &Proc) -> Option<&App> {
        let exe = p.exe.rsplit('/').next().unwrap_or("");
        [&*p.name, exe].into_iter().filter(|k| !k.is_empty()).find_map(|k| self.find(k))
    }

    pub fn icon(&mut self, name: &str) -> Option<PathBuf> {
        if let Some(p) = self.icons.get(name) {
            return p.clone();
        }
        let p = self.search(name);
        self.icons.insert(name.into(), p.clone());
        p
    }

    fn search(&self, name: &str) -> Option<PathBuf> {
        if name.is_empty() {
            return None;
        }
        if name.starts_with('/') {
            return Some(PathBuf::from(name)).filter(|p| p.exists());
        }
        for t in &self.themes {
            for s in ["48x48/apps", "apps/48", "64x64/apps", "apps/64", "scalable/apps", "apps/scalable", "128x128/apps", "256x256/apps", "32x32/apps", "apps/32", "512x512/apps", "apps/22", "24x24/apps", "16x16/apps", ""] {
                for ext in ["svg", "png"] {
                    let p = t.join(s).join(format!("{name}.{ext}"));
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
        None
    }
}

fn theme_name() -> String {
    let ini = |f: PathBuf, key: &str| {
        let t = std::fs::read_to_string(f).ok()?;
        let mut on = false;
        for l in t.lines() {
            if l.starts_with('[') {
                on = l == "[Icons]" || l == "[Settings]";
            } else if on {
                if let Some(v) = l.strip_prefix(key).and_then(|r| r.trim_start().strip_prefix('=')) {
                    return Some(v.trim().to_string());
                }
            }
        }
        None
    };
    ini(config_home().join("kdeglobals"), "Theme")
        .or_else(|| ini(config_home().join("gtk-4.0/settings.ini"), "gtk-icon-theme-name"))
        .or_else(|| ini(config_home().join("gtk-3.0/settings.ini"), "gtk-icon-theme-name"))
        .unwrap_or_else(|| "breeze".into())
}

fn icon_dirs() -> Vec<PathBuf> {
    let bases: Vec<PathBuf> = std::iter::once(home().join(".icons")).chain(data_dirs().into_iter().map(|d| d.join("icons"))).collect();
    let mut themes = vec![theme_name()];
    let mut i = 0;
    while i < themes.len() && i < 12 {
        for b in &bases {
            if let Ok(t) = std::fs::read_to_string(b.join(&themes[i]).join("index.theme")) {
                for l in t.lines().filter_map(|l| l.strip_prefix("Inherits=")) {
                    for n in l.split(',').map(|n| n.trim().to_string()) {
                        if !themes.contains(&n) {
                            themes.push(n);
                        }
                    }
                }
            }
        }
        i += 1;
    }
    themes.retain(|t| t != "hicolor");
    themes.extend(["hicolor".into(), "breeze".into(), "Adwaita".into()]);
    let mut out: Vec<PathBuf> = themes.iter().flat_map(|t| bases.iter().map(move |b| b.join(t))).filter(|p| p.is_dir()).collect();
    out.extend(data_dirs().into_iter().map(|d| d.join("pixmaps")).filter(|p| p.is_dir()));
    out
}

/// Processes that belong together, the way a person would count applications.
pub struct Group {
    pub key: String,
    pub name: String,
    pub icon: String,
    /// Indices into the process list, main process first.
    pub members: Vec<usize>,
}

pub fn group(procs: &[Proc], ix: &Index) -> Vec<Group> {
    let mut map: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, p) in procs.iter().enumerate() {
        let key = if p.kernel {
            "kernel".into()
        } else if !p.app.is_empty() {
            format!("app:{}", p.app)
        } else {
            format!("{}:{}", p.uid, p.name)
        };
        map.entry(key).or_default().push(i);
    }
    map.into_iter()
        .map(|(key, mut members)| {
            members.sort_by_key(|&i| (procs[i].start, procs[i].pid));
            let main = &procs[members[0]];
            let app = if key == "kernel" {
                None
            } else {
                // The launcher may be a wrapper script, so also look at what it started.
                ix.find(&main.app).filter(|_| !main.app.is_empty()).or_else(|| members.iter().take(4).find_map(|&i| ix.of(&procs[i])))
            };
            let name = match app {
                Some(a) => a.name.clone(),
                None if key == "kernel" => "Linux kernel".into(),
                None => {
                    // An unknown app is best named after its hungriest process.
                    let big = members.iter().max_by(|a, b| procs[**a].mem.total_cmp(&procs[**b].mem)).unwrap();
                    procs[if main.app.is_empty() { members[0] } else { *big }].name.to_string()
                }
            };
            Group { key, name, icon: app.map(|a| a.icon.clone()).unwrap_or_default(), members }
        })
        .collect()
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_files() {
        let e = desktop_entry("[Desktop Entry]\nName=Web\nExec=env A=1 /usr/bin/web --new %U\n[Desktop Action x]\nName=No\n");
        assert_eq!(e["Name"], "Web");
        assert_eq!(exec_name(e["Exec"]).as_deref(), Some("web"));
    }
}
