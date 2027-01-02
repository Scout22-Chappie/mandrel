//--- Copyright (C) 2025 Saki Komikado <komietty@gmail.com>,
//--- This Source Code Form is subject to the terms of the Mozilla Public License v.2.0.

use crate::csg::triangulation::Pt;
use crate::csg::{Real, Vec2};

pub fn compute_flat_tree(pts: &mut [Pt]) {
    if pts.len() <= 8 {
        return;
    }
    compute_flat_tree_impl(pts, true);
}

fn compute_flat_tree_impl(pts: &mut [Pt], sort_x: bool) {
    let eq = std::cmp::Ordering::Equal;
    if sort_x {
        pts.sort_by(|a, b| a.pos.x.partial_cmp(&b.pos.x).unwrap_or(eq));
    } else {
        pts.sort_by(|a, b| a.pos.y.partial_cmp(&b.pos.y).unwrap_or(eq));
    }

    if pts.len() < 2 {
        return;
    }

    let (l, mr) = pts.split_at_mut(pts.len() / 2);
    if !mr.is_empty() {
        let (_, r) = mr.split_first_mut().unwrap();
        compute_flat_tree_impl(l, !sort_x);
        compute_flat_tree_impl(r, !sort_x);
    }
}

pub fn compute_query_flat_tree<F>(pts: &[Pt], rect: &Rect, mut func: F)
where
    F: FnMut(&Pt),
{
    // The median stays at the split; recursive sorts never move a point
    // across it. Inclusive tests retain ties. In-order traversal preserves
    // the previous linear scan's exact callback order. Small roots are unsorted.
    fn visit(pts: &[Pt], rect: &Rect, x: bool, func: &mut impl FnMut(&Pt)) {
        if pts.len() <= 8 {
            for p in pts {
                if rect.contains(&p.pos) {
                    func(p)
                }
            }
            return;
        }
        let (left, tail) = pts.split_at(pts.len() / 2);
        let mid = &tail[0];
        let (lo, v, hi) = if x {
            (rect.min.x, mid.pos.x, rect.max.x)
        } else {
            (rect.min.y, mid.pos.y, rect.max.y)
        };
        if lo <= v {
            visit(left, rect, !x, func)
        }
        if rect.contains(&mid.pos) {
            func(mid)
        }
        if v <= hi {
            visit(&tail[1..], rect, !x, func)
        }
    }
    visit(pts, rect, true, &mut func)
}
#[derive(Clone)]
pub struct Rect {
    pub min: Vec2,
    pub max: Vec2,
}

impl Rect {
    pub fn default() -> Self {
        Self {
            min: Vec2::splat(crate::fixed::Q::MAX),
            max: Vec2::splat(-crate::fixed::Q::MAX),
        }
    }

    pub fn new(a: &Vec2, b: &Vec2) -> Self {
        Self {
            min: (*a).min(*b),
            max: (*a).max(*b),
        }
    }

    pub fn contains(&self, p: &Vec2) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y
    }

    pub fn size(&self) -> Vec2 {
        self.max - self.min
    }

    pub fn scale(&self) -> Real {
        let a_min = self.min.x.abs().max(self.min.y.abs());
        let a_max = self.max.x.abs().max(self.max.y.abs());
        a_min.max(a_max)
    }

    pub fn union(&mut self, p: Vec2) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }
}

#[test]
fn perf_pruning_matches_ordered_scan() {
    let point = |x: i32, y: i32| Vec2::new(crate::fixed::q(x), crate::fixed::q(y));
    for n in [0, 1, 8, 9, 17, 128, 1025] {
        let mut pts: Vec<_> = (0..n)
            .map(|i| Pt {
                idx: i,
                pos: point(i as i32 % 13 - 7, i as i32 % 19 - 10),
            })
            .collect();
        compute_flat_tree(&mut pts);
        for x in -9..10 {
            for width in [0, 1, 4, 25] {
                let r = Rect::new(&point(x, -3), &point(x + width, 4));
                let expected: Vec<_> = pts
                    .iter()
                    .filter(|p| r.contains(&p.pos))
                    .map(|p| p.idx)
                    .collect();
                let mut got = Vec::new();
                compute_query_flat_tree(&pts, &r, |p| got.push(p.idx));
                assert_eq!(got, expected);
            }
        }
    }
}
