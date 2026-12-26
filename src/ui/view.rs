//! Everything the interface asks for while drawing. It only reads, and it has its own storage,
//! so drawing can never collide with an action that is being carried out.
use crate::fmt;
use crate::history::History;
use crate::store::{self, Store};
use crate::Api;
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Default)]
pub struct View {
    pub store: Store,
    /// Recorded values for graphs that look back further than live memory reaches.
    pub day: History,
    pub subs: HashMap<i32, String>,
    pub warns: HashMap<i32, (String, f32)>,
    pub hist: History,
    pub hist_span: (f64, f64),
}

thread_local! { static VIEW: RefCell<View> = RefCell::default(); }

pub fn read<R: Default>(f: impl FnOnce(&View) -> R) -> R {
    VIEW.with(|v| v.try_borrow().map(|v| f(&v)).unwrap_or_default())
}

pub fn write<R>(f: impl FnOnce(&mut View) -> R) -> R {
    VIEW.with(|v| f(&mut v.borrow_mut()))
}

pub const LIVE_MAX: f64 = 3600.0;

/// "metric|seconds|min|max|metrics sharing the scale"
struct Src<'a> {
    id: &'a str,
    secs: f64,
    min: f32,
    max: f32,
    share: Vec<String>,
}

fn src<'a>(v: &View, s: &'a str) -> Src<'a> {
    let mut p = s.split('|');
    let id = p.next().unwrap_or("");
    let secs = p.next().and_then(|x| x.parse().ok()).unwrap_or(60.0f64).max(1.0);
    let min = p.next().and_then(|x| x.parse().ok()).unwrap_or(0.0);
    let max = p.next().and_then(|x| x.parse::<f32>().ok());
    let mut share: Vec<String> = p.next().unwrap_or("").split(',').filter(|x| !x.is_empty()).map(Into::into).collect();
    if share.is_empty() {
        share.push(id.into());
    }
    let max = max.unwrap_or_else(|| v.store.scale(&share, secs.min(LIVE_MAX)));
    Src { id, secs, min, max: if max > min { max } else { min + 1.0 }, share }
}

fn points(v: &View, s: &Src, w: f32) -> Vec<(f32, f32)> {
    if s.secs > LIVE_MAX {
        let end = v.store.last_time();
        return v.day.points(&v.store.resolve(s.id), end - s.secs, end, w);
    }
    v.store.points(s.id, s.secs, w)
}

pub fn text(id: &str) -> String {
    read(|v| {
        if let Some(t) = id.strip_prefix("sub:").and_then(|t| t.parse().ok()) {
            return v.subs.get(&t).map(|m| subtitle(v, m)).unwrap_or_default();
        }
        match id {
            "" => String::new(),
            i if i.starts_with("top.") => String::new(),
            _ => v.store.text(id),
        }
    })
}

/// The quiet line under a tile's title.
fn subtitle(v: &View, id: &str) -> String {
    let Some(i) = v.store.info(id) else { return String::new() };
    let of = |used: &str, total: Option<f32>| {
        let (Some(u), Some(t)) = (v.store.latest(used), total) else { return i.device.clone() };
        let g = 1073741824.0;
        if t < g { return i.device.clone() }
        format!("{:.1} / {:.0} GB", u / g, t / g)
    };
    match id {
        "mem.usage" => of("mem.used", v.store.info("mem.used").and_then(|i| i.max)),
        "gpu.vram" => of("gpu.vramused", v.store.info("gpu.vramused").and_then(|i| i.max)),
        _ => i.device.clone(),
    }
}

fn axis(s: &str, i: i32) -> String {
    read(|v| {
        let s = src(v, s);
        let unit = v.store.unit(s.id);
        fmt::plain(s.min + (s.max - s.min) * i as f32 / 4.0, unit)
    })
}

fn part(s: &str) -> f32 {
    read(|v| {
        let s = src(v, s);
        let (Some(x), Some(i)) = (v.store.latest(s.id), v.store.info(s.id)) else { return -1.0 };
        // Without a natural full scale a filled bar would mean nothing.
        if i.max.is_none() && i.unit != crate::sys::Unit::Percent {
            return -1.0;
        }
        ((x - s.min) / (s.max - s.min)).clamp(0.0, 1.0)
    })
}

fn probe(s: &str, frac: f32) -> String {
    read(|v| {
        let s = src(v, s);
        if s.secs > LIVE_MAX {
            let end = v.store.last_time();
            let t = end - s.secs * (1.0 - frac as f64);
            let Some(k) = v.day.times.iter().enumerate().min_by(|a, b| (a.1 - t).abs().total_cmp(&(b.1 - t).abs())).filter(|x| (x.1 - t).abs() < s.secs / 50.0).map(|x| x.0) else { return String::new() };
            let x = v.day.series.get(&v.store.resolve(s.id)).and_then(|x| x.get(k)).copied().unwrap_or(f32::NAN);
            return format!("{}   {}", fmt::clock(v.day.times[k]), fmt::plain(x, v.store.unit(s.id)));
        }
        let mut when = None;
        let vals: Vec<String> = s
            .share
            .iter()
            .filter_map(|id| {
                let (t, x) = v.store.sample_at(id, s.secs, frac as f64)?;
                when = Some(t);
                Some(fmt::plain(x, v.store.unit(id)))
            })
            .collect();
        when.map(|t| format!("{}   {}", fmt::clock(t), vals.join("  /  "))).unwrap_or_default()
    })
}

/// Part of a 270 degree dial, drawn in a 100 by 100 box.
fn arc(p: f32) -> String {
    let p = p.clamp(0.0, 1.0);
    let at = |a: f32| {
        let r = (135.0 + a).to_radians();
        (50.0 + 45.0 * r.cos(), 50.0 + 45.0 * r.sin())
    };
    let (a, b) = (at(0.0), at(270.0 * p));
    format!("M {:.2} {:.2} A 45 45 0 {} 1 {:.2} {:.2}", a.0, a.1, (270.0 * p > 180.0) as u8, b.0, b.1)
}

pub fn bind(a: &Api) {
    a.on_text(|id, _| text(&id).into());
    a.on_part(|s, _| part(&s));
    a.on_line(|s, w, h, _| read(|v| { let s = src(v, &s); store::path(&points(v, &s, w), h, s.min, s.max, false) }).into());
    a.on_area(|s, w, h, _| read(|v| { let s = src(v, &s); store::path(&points(v, &s, w), h, s.min, s.max, true) }).into());
    a.on_bars(|s, w, h, _| read(|v| { let s = src(v, &s); store::bars(&points(v, &s, w), w, h, s.min, s.max) }).into());
    a.on_axis(|s, i, _| axis(&s, i).into());
    a.on_probe(|s, f, _| probe(&s, f).into());
    a.on_warned(|id, _| read(|v| v.warns.get(&id).is_some_and(|(m, lim)| v.store.latest(m).is_some_and(|x| x > *lim))));
    a.on_arc(|p| arc(p).into());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dial() {
        assert_eq!(arc(1.0), "M 18.18 81.82 A 45 45 0 1 1 81.82 81.82");
        assert!(arc(0.5).ends_with("0 0 1 50.00 5.00"));
    }
}
