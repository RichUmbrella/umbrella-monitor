//! Tray icon with the most important readings and quick actions.
use super::{with, State};
use ksni::menu::{CheckmarkItem, RadioGroup, RadioItem, StandardItem, SubMenu};
use ksni::MenuItem;

#[derive(Default, Clone, PartialEq)]
pub struct Info {
    lines: Vec<String>,
    layouts: Vec<String>,
    layout: usize,
    paused: bool,
}

pub struct Tray(Info);
pub struct Handle {
    h: ksni::blocking::Handle<Tray>,
    last: Info,
    when: f64,
}

fn later(f: impl FnOnce(&mut State) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || with(f));
}

fn item(label: &str, f: fn(&mut State)) -> MenuItem<Tray> {
    StandardItem { label: label.into(), activate: Box::new(move |_| later(f)), ..Default::default() }.into()
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        super::APP_ID.into()
    }
    fn title(&self) -> String {
        "Umbrella Monitor".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        const SIZES: [(i32, &[u8]); 3] = [
            (22, include_bytes!("../../packaging/tray-22.rgba")),
            (32, include_bytes!("../../packaging/tray-32.rgba")),
            (64, include_bytes!("../../packaging/tray-64.rgba")),
        ];
        // The tray protocol wants ARGB in network byte order.
        SIZES.iter().map(|&(s, d)| ksni::Icon { width: s, height: s, data: d.chunks_exact(4).flat_map(|p| [p[3], p[0], p[1], p[2]]).collect() }).collect()
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip { title: "Umbrella Monitor".into(), description: self.0.lines.join("<br>"), ..Default::default() }
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        later(|s| s.show());
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        let i = &self.0;
        let names = i.layouts.clone();
        let mut v: Vec<MenuItem<Self>> = i.lines.iter().map(|l| StandardItem { label: l.clone(), enabled: false, ..Default::default() }.into()).collect();
        v.push(MenuItem::Separator);
        v.push(item("Open Umbrella Monitor", |s| s.show()));
        v.push(item("New mini monitor", |s| s.open_mini(Default::default())));
        v.push(
            SubMenu {
                label: "Dashboard layout".into(),
                submenu: vec![RadioGroup {
                    selected: i.layout,
                    select: Box::new(move |_, n| {
                        if let Some(n) = names.get(n).cloned() {
                            later(move |s| s.use_layout(&n));
                        }
                    }),
                    options: i.layouts.iter().map(|l| RadioItem { label: l.clone(), ..Default::default() }).collect(),
                }
                .into()],
                ..Default::default()
            }
            .into(),
        );
        v.push(CheckmarkItem { label: "Pause monitoring".into(), checked: i.paused, activate: Box::new(|t: &mut Self| { let on = !t.0.paused; later(move |s| s.pause(on)) }), ..Default::default() }.into());
        v.push(MenuItem::Separator);
        v.push(item("Exit", |s| s.quit()));
        v
    }
}

pub fn start() -> Option<Handle> {
    use ksni::blocking::TrayMethods;
    match Tray(Info::default()).spawn() {
        Ok(h) => Some(Handle { h, last: Info::default(), when: 0.0 }),
        Err(e) => {
            eprintln!("no system tray: {e}");
            None
        }
    }
}

impl State {
    pub fn update_tray(&mut self) {
        let Some(t) = self.tray.as_mut() else { return };
        let layouts = self.cfg.layout_names();
        let mut i = Info { layout: layouts.iter().position(|l| *l == self.cfg.layout).unwrap_or(0), layouts, paused: self.paused, lines: t.last.lines.clone() };
        // A changing tooltip wakes the desktop's panel, so readings go there only now and then.
        let now = crate::sys::sampler::now();
        if (now - t.when).abs() >= 5.0 {
            t.when = now;
            i.lines = super::view::read(|v| {
                let mut l = vec![format!("CPU {}", v.store.text("cpu.usage"))];
                if v.store.latest("gpu.usage").is_some() {
                    l.push(format!("GPU {}", v.store.text("gpu.usage")));
                }
                l.push(format!("Memory {}", v.store.text("mem.usage")));
                l.push(format!("Network ↓ {}  ↑ {}", v.store.text("net.down"), v.store.text("net.up")));
                l
            });
        }
        if i != t.last {
            t.last = i.clone();
            t.h.update(move |t| t.0 = i);
        }
    }
}
