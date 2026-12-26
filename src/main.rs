mod alerts;
mod config;
#[cfg(feature = "demo")]
mod demo;
mod diagnostics;
mod fmt;
mod grid;
mod history;
mod os;
mod store;
mod sys;
mod ui;

slint::include_modules!();

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    if has("--help") || has("-h") {
        println!("Umbrella Monitor {}\n\n  --minimized            start in the system tray\n  --dump                 print one set of readings and exit\n  --export-profiles DIR  write the built-in dashboard layouts as files\n  --version              print the version", env!("CARGO_PKG_VERSION"));
    } else if has("--version") {
        println!("{}", env!("CARGO_PKG_VERSION"));
    } else if has("--dump") {
        dump();
    } else if let Some(i) = args.iter().position(|a| a == "--export-profiles") {
        let dir = std::path::PathBuf::from(args.get(i + 1).map_or(".", |d| d.as_str()));
        for p in config::PRESETS {
            let l = config::preset(p).unwrap();
            let f = dir.join(format!("{}.json", p.to_lowercase().replace(' ', "-")));
            os::write_atomic(&f, &serde_json::to_vec_pretty(&l).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        }
    } else if !ui::already_running() {
        if let Err(e) = ui::run(has("--minimized")) {
            eprintln!("Umbrella Monitor could not start: {e}");
            std::process::exit(1);
        }
    }
}

/// One set of readings, for bug reports and for checking accuracy.
fn dump() {
    let (tx, rx) = std::sync::mpsc::channel();
    let _c = sys::sampler::start(1000, 5, move |s| drop(tx.send(s)));
    let s = rx.iter().nth(4).unwrap();
    for (i, v) in s.infos.iter().zip(&s.values) {
        println!("{:34} {:12.2} {:?} [{}] {}", i.id, v, i.unit, i.device, i.missing.as_deref().unwrap_or(""));
    }
    let mut p = s.procs.unwrap();
    p.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    for p in p.iter().take(12) {
        println!("{} {} app={} cpu={:.2} mem={:.0}M gpu={:?} vram={:?} net={:?}/{:?}", p.pid, p.name, p.app, p.cpu, p.mem / 1e6, p.gpu, p.vram, p.down, p.up);
    }
}
