//--- Copyright (C) 2025 Saki Komikado <komietty@gmail.com>,
//--- This Source Code Form is subject to the terms of the Mozilla Public License v.2.0.

pub type Vec2u = glam::USizeVec2;
pub type Vec3u = glam::USizeVec3;
pub use crate::fixed::{Q as Real, V2 as Vec2, V3 as Vec3, V4 as Vec4};
// Relative tolerance of the original serial kernel, 10^-12 rounded to Q127.128.
pub const K_PRECISION: Real = Real(bnum::n!(340282366920938463463374607I256));
pub const K_BEST: Real = Real(bnum::n!(
    -57896044618658097711785492504343953926634992332820282019728792003956564819967I256
));
#[derive(PartialEq)]
pub enum OpType {
    Add,
    Subtract,
    Intersect,
}

#[derive(Clone, Debug)]
pub struct Half {
    pub tail: usize,
    pub head: usize,
    pub pair: usize,
    pub prop: usize,
}

impl Default for Half {
    fn default() -> Self {
        Self {
            tail: usize::MAX,
            head: usize::MAX,
            pair: usize::MAX,
            prop: usize::MAX,
        }
    }
}

impl Half {
    pub fn new(tail: usize, head: usize, pair: usize, prop: usize) -> Self {
        Self {
            tail,
            head,
            pair,
            prop,
        }
    }
    pub fn tmp(tail: usize, head: usize) -> Self {
        Self {
            tail,
            head,
            pair: usize::MAX,
            prop: usize::MAX,
        }
    }
    pub fn tail(&self) -> Option<usize> {
        if self.tail == usize::MAX {
            None
        } else {
            Some(self.tail)
        }
    }
    pub fn head(&self) -> Option<usize> {
        if self.head == usize::MAX {
            None
        } else {
            Some(self.head)
        }
    }
    pub fn pair(&self) -> Option<usize> {
        if self.pair == usize::MAX {
            None
        } else {
            Some(self.pair)
        }
    }
    pub fn is_fwd(&self) -> bool {
        self.tail < self.head
    }
}

pub fn face_of(hid: usize) -> usize {
    hid / 3
}
pub fn next_of(hid: usize) -> usize {
    let mut i = hid + 1;
    if i.is_multiple_of(3) {
        i -= 3;
    }
    i
}

#[derive(Clone, Debug, Copy)]
pub struct Tref {
    pub mid: usize, // mesh id
    pub fid: usize, // face id
    pub pid: i32,   // planer id
}

impl Default for Tref {
    fn default() -> Self {
        Self {
            mid: usize::MAX,
            fid: usize::MAX,
            pid: -1,
        }
    }
}

pub fn det2x2(a: &Vec2, b: &Vec2) -> Real {
    a.x * b.y - a.y * b.x
}

pub fn get_aa_proj_matrix(n: &Vec3) -> (Vec3, Vec3) {
    let a = n.abs();
    let m: Real;
    let r1: Vec3;
    let r2: Vec3;

    if a.z > a.x && a.z > a.y {
        r1 = Vec3::new(crate::fixed::ONE, crate::fixed::ZERO, crate::fixed::ZERO);
        r2 = Vec3::new(crate::fixed::ZERO, crate::fixed::ONE, crate::fixed::ZERO);
        m = n.z;
    }
    // preserve x, y
    else if a.y > a.x {
        r1 = Vec3::new(crate::fixed::ZERO, crate::fixed::ZERO, crate::fixed::ONE);
        r2 = Vec3::new(crate::fixed::ONE, crate::fixed::ZERO, crate::fixed::ZERO);
        m = n.y;
    }
    // preserve z, x
    else {
        r1 = Vec3::new(crate::fixed::ZERO, crate::fixed::ONE, crate::fixed::ZERO);
        r2 = Vec3::new(crate::fixed::ZERO, crate::fixed::ZERO, crate::fixed::ONE);
        m = n.x;
    } // preserve y, z

    if m < crate::fixed::ZERO {
        (-r1, r2)
    } else {
        (r1, r2)
    }
}

pub fn compute_aa_proj(p: &(Vec3, Vec3), v: &Vec3) -> Vec2 {
    Vec2::new(p.0.dot(*v), p.1.dot(*v))
}

pub fn is_ccw_2d(p0: &Vec2, p1: &Vec2, p2: &Vec2, t: Real) -> i32 {
    // Compare 4 det² to max(edge²) t² before any rescaling. At full
    // range a coordinate difference is 257 bits, the square of the
    // determinant fits in 1030, and both sides have the same denominator.
    use bnum::{
        cast::As,
        types::{I1024, I2048},
    };
    let length2 = |p: &Vec2| {
        let x = p.x.0.as_::<I1024>() - p0.x.0.as_::<I1024>();
        let y = p.y.0.as_::<I1024>() - p0.y.0.as_::<I1024>();
        (x * x + y * y).as_::<I2048>()
    };
    let area = crate::fixed::determinant(*p0, *p1, *p2).as_::<I2048>();
    let tolerance = t.0.as_::<I2048>();
    if (area * area) << 2u32 <= length2(p1).max(length2(p2)) * tolerance * tolerance {
        0
    } else if area.is_negative() {
        -1
    } else {
        1
    }
}

pub fn is_ccw_3d(p0: &Vec3, p1: &Vec3, p2: &Vec3, n: &Vec3, t: Real) -> i32 {
    let p = get_aa_proj_matrix(n);
    is_ccw_2d(
        &compute_aa_proj(&p, p0),
        &compute_aa_proj(&p, p1),
        &compute_aa_proj(&p, p2),
        t,
    )
}

pub fn safe_normalize(v: Vec2) -> Vec2 {
    let n = v.normalize();
    if n.x.is_finite() && n.y.is_finite() {
        n
    } else {
        Vec2::new(crate::fixed::ZERO, crate::fixed::ZERO)
    }
}
