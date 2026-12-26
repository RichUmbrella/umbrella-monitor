//! Tile placement on a 12-column grid: no overlaps, no holes above a tile.
pub const COLS: i32 = 12;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rect {
    pub id: u32,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn hits(&self, o: &Rect) -> bool {
        self.id != o.id && self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
}

fn free(r: &Rect, placed: &[Rect]) -> bool {
    !placed.iter().any(|p| p.hits(r))
}

/// Let every tile float up as far as it goes, in reading order. `first` is placed before others
/// at the same height, so the tile being moved wins its spot.
pub fn compact(tiles: &[Rect], first: Option<u32>) -> Vec<Rect> {
    let mut order: Vec<Rect> = tiles.to_vec();
    order.sort_by_key(|r| (r.y, Some(r.id) != first, r.x));
    let mut placed: Vec<Rect> = vec![];
    for mut r in order {
        r.w = r.w.clamp(1, COLS);
        r.h = r.h.max(1);
        r.x = r.x.clamp(0, COLS - r.w);
        r.y = r.y.max(0);
        while !free(&r, &placed) {
            r.y += 1;
        }
        while r.y > 0 && free(&Rect { y: r.y - 1, ..r }, &placed) {
            r.y -= 1;
        }
        placed.push(r);
    }
    // Keep the caller's order, so tiles keep their identity on screen.
    tiles.iter().map(|t| *placed.iter().find(|p| p.id == t.id).unwrap()).collect()
}

/// Move or resize one tile to `to`; the others make room.
pub fn place(tiles: &[Rect], to: Rect) -> Vec<Rect> {
    let to = Rect { w: to.w.clamp(1, COLS), ..to };
    let to = Rect { x: to.x.clamp(0, COLS - to.w), y: to.y.max(0), ..to };
    let mut v = tiles.to_vec();
    let Some(i) = v.iter().position(|t| t.id == to.id) else { return v };
    let from = v[i];
    v[i] = to;
    if (from.w, from.h) == (to.w, to.h) {
        let hit: Vec<usize> = (0..v.len()).filter(|&j| v[j].hits(&to)).collect();
        let cover = |o: &Rect| ((to.x + to.w).min(o.x + o.w) - to.x.max(o.x)) * ((to.y + to.h).min(o.y + o.h) - to.y.max(o.y));
        // Dropping mostly onto a tile of the same size swaps the two.
        if let Some(&j) = hit.iter().find(|&&j| (v[j].w, v[j].h) == (to.w, to.h) && cover(&v[j]) * 2 >= to.w * to.h) {
            let o = v[j];
            (v[i].x, v[i].y) = (o.x, o.y);
            (v[j].x, v[j].y) = (from.x, from.y);
        } else if !hit.is_empty() && from.w == COLS && from.y > to.y {
            // A full-width tile dragged upward slides in above whatever it covers.
            v[i].y = hit.iter().map(|&j| v[j].y).min().unwrap();
        }
    }
    compact(&v, Some(to.id))
}

/// First gap that fits a new tile, scanning in reading order.
pub fn spot(tiles: &[Rect], w: i32, h: i32) -> (i32, i32) {
    let bottom = tiles.iter().map(|t| t.y + t.h).max().unwrap_or(0);
    for y in 0..=bottom {
        for x in 0..=COLS - w {
            if free(&Rect { id: u32::MAX, x, y, w, h }, tiles) {
                return (x, y);
            }
        }
    }
    (0, bottom)
}

/// Re-flow into half-width slots for narrow windows.
pub fn narrow(tiles: &[Rect]) -> Vec<Rect> {
    let mut order = tiles.to_vec();
    order.sort_by_key(|r| (r.y, r.x));
    let mut placed: Vec<Rect> = vec![];
    for r in order {
        let w = if r.w >= 6 { COLS } else { 6 };
        let (x, y) = spot(&placed, w, r.h);
        placed.push(Rect { x, y, w, ..r });
    }
    tiles.iter().map(|t| *placed.iter().find(|p| p.id == t.id).unwrap()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn r(id: u32, x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { id, x, y, w, h }
    }
    fn ok(v: &[Rect]) {
        for a in v {
            assert!(a.x >= 0 && a.y >= 0 && a.x + a.w <= COLS, "{a:?}");
            assert!(!v.iter().any(|b| a.hits(b)), "{a:?} overlaps in {v:?}");
        }
    }
    fn std() -> Vec<Rect> {
        vec![r(1, 0, 0, 6, 11), r(2, 6, 0, 6, 11), r(3, 0, 11, 4, 9), r(4, 4, 11, 4, 9), r(5, 8, 11, 4, 9), r(6, 0, 20, 12, 20)]
    }
    #[test]
    fn swapping_keeps_the_rest() {
        let v = place(&std(), r(1, 5, 1, 6, 11));
        ok(&v);
        assert_eq!((v[0], v[1]), (r(1, 6, 0, 6, 11), r(2, 0, 0, 6, 11)));
        assert_eq!(v[2..], std()[2..]);
    }
    #[test]
    fn table_can_move_to_the_top() {
        let v = place(&std(), r(6, 0, 0, 12, 20));
        ok(&v);
        assert_eq!(v[5].y, 0);
    }
    #[test]
    fn any_move_or_resize_never_overlaps() {
        // Small deterministic generator: every run tries the same 5000 edits.
        let mut s = 7u32;
        let mut n = |m: i32| {
            s = s.wrapping_mul(1103515245).wrapping_add(12345);
            ((s >> 16) as i32) % m
        };
        let mut v = std();
        for _ in 0..5000 {
            let t = v[n(6) as usize];
            let to = if n(2) == 0 { r(t.id, n(16) - 2, n(50) - 3, t.w, t.h) } else { r(t.id, t.x, t.y, n(14), 1 + n(20)) };
            v = place(&v, to);
            ok(&v);
            assert_eq!(compact(&v, None), v, "result must already be settled");
        }
        ok(&narrow(&v));
    }
    #[test]
    fn new_tiles_fill_gaps() {
        assert_eq!(spot(&[r(1, 0, 0, 8, 5)], 4, 5), (8, 0));
        assert_eq!(spot(&[r(1, 0, 0, 8, 5)], 6, 5), (0, 5));
    }
}
