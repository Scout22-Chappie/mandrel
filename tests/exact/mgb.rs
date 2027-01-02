//! Read the delivery independently of Studio, using the active node bindings.
use super::lattice::{D, ZERO, d};
use serde_json::Value;
use std::{
    ops::{Mul, Sub},
    path::Path,
};

pub struct Asset {
    pub doc: Value,
    pub payload: Vec<u8>,
}
fn index(v: &Value) -> usize {
    v.as_u64().unwrap().try_into().unwrap()
}
impl Asset {
    pub fn open(path: impl AsRef<Path>) -> Self {
        let mut bytes = std::fs::read(path).unwrap();
        let word = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
        assert_eq!(&bytes[..4], b"MGB\0");
        assert_eq!(word(4), 1);
        assert_eq!(word(8), bytes.len());
        assert_eq!(&bytes[16..20], b"JSON");
        let end = 20 + word(12);
        let doc: Value = serde_json::from_slice(&bytes[20..end]).unwrap();
        assert_eq!(doc["asset"]["format"], "mandrel-binary-1");
        assert_eq!(&bytes[end + 4..end + 8], b"BIN\0");
        let size = word(end);
        assert_eq!(end + 8 + size, bytes.len());
        assert_eq!(
            index(&doc["buffers"][0]["byteLength"]).next_multiple_of(4),
            size
        );
        let asset = Self {
            doc,
            payload: bytes.split_off(end + 8),
        };
        for a in asset.doc["accessors"].as_array().unwrap() {
            let code = index(&a["componentType"]);
            assert!(matches!(code, 5120..=5125 | 0x4d51));
        }
        asset
    }
    pub fn images(&self) -> usize {
        self.doc
            .get("images")
            .map_or(0, |v| v.as_array().unwrap().len())
    }
    pub fn mesh_id(&self, node: usize) -> usize {
        index(&self.doc["nodes"][node]["mesh"])
    }
    pub fn prim(&self, node: usize) -> &Value {
        &self.doc["meshes"][self.mesh_id(node)]["primitives"][0]
    }
    fn rows(&self, id: &Value, n: usize) -> Vec<&[u8]> {
        let a = &self.doc["accessors"][index(id)];
        assert_eq!(a["type"], ["", "SCALAR", "VEC2", "VEC3", "VEC4"][n]);
        let unit = match index(&a["componentType"]) {
            5121 => 1,
            5123 => 2,
            5125 => 4,
            0x4d51 => 32,
            _ => panic!("unexpected component"),
        };
        let width = n * unit;
        let v = &self.doc["bufferViews"][index(&a["bufferView"])];
        let offset = |obj: &Value| obj.get("byteOffset").map_or(0, index);
        let start = offset(v);
        let view = &self.payload[start..start + index(&v["byteLength"])];
        let stride = v.get("byteStride").map_or(width, index);
        assert!(stride >= width && stride.is_multiple_of(unit));
        assert!(index(&a["count"]) > 0);
        (0..index(&a["count"]))
            .map(|i| {
                let p = offset(a) + i * stride;
                &view[p..p + width]
            })
            .collect()
    }
    pub fn attribute<const N: usize>(&self, name: &str) -> Vec<[D; N]> {
        let id = &self.prim(0)["attributes"][name];
        assert_eq!(self.doc["accessors"][index(id)]["componentType"], 0x4d51);
        self.rows(id, N)
            .iter()
            .map(|row| std::array::from_fn(|i| D::read(&row[i * 32..(i + 1) * 32])))
            .collect()
    }
    pub fn colors(&self) -> Vec<[u8; 4]> {
        let id = &self.prim(0)["attributes"]["COLOR_0"];
        let a = &self.doc["accessors"][index(id)];
        assert_eq!(a["componentType"], 5121);
        assert_eq!(a["normalized"], true);
        self.rows(id, 4)
            .into_iter()
            .map(|row| row.try_into().unwrap())
            .collect()
    }
    pub fn indices(&self) -> Vec<u32> {
        let id = &self.prim(0)["indices"];
        let n = self.attribute::<3>("POSITION").len();
        self.rows(id, 1)
            .into_iter()
            .map(|row| {
                let i = match row.len() {
                    1 => u32::from(row[0]),
                    2 => u32::from(u16::from_le_bytes(row.try_into().unwrap())),
                    4 => u32::from_le_bytes(row.try_into().unwrap()),
                    _ => panic!("unexpected index width"),
                };
                assert!((i as usize) < n);
                i
            })
            .collect()
    }
}
impl D {
    pub fn hypot(self, y: Self) -> Self {
        (self * self + y * y).sqrt()
    }
}
impl std::iter::Sum for D {
    fn sum<I: Iterator<Item = D>>(iter: I) -> Self {
        iter.fold(ZERO, |a, b| a + b)
    }
}
#[derive(Clone, Copy)]
pub struct Point {
    pub x: D,
    pub y: D,
    pub z: D,
}
impl Point {
    pub const ZERO: Self = Self {
        x: ZERO,
        y: ZERO,
        z: ZERO,
    };
    pub fn new(x: D, y: D, z: D) -> Self {
        Self { x, y, z }
    }
    pub fn from([x, y, z]: [D; 3]) -> Self {
        Self { x, y, z }
    }
    pub fn length(self) -> D {
        (self.x * self.x + self.y * self.y + self.z * self.z).sqrt()
    }
    pub fn distance(self, r: Self) -> D {
        (self - r).length()
    }
    pub fn abs(self) -> Self {
        Self::new(self.x.abs(), self.y.abs(), self.z.abs())
    }
    pub fn max(self, r: Self) -> Self {
        Self::new(self.x.max(r.x), self.y.max(r.y), self.z.max(r.z))
    }
    pub fn truncate(self) -> Self {
        Self { z: ZERO, ..self }
    }
}
impl Sub for Point {
    type Output = Self;
    fn sub(self, r: Self) -> Self {
        Self::new(self.x - r.x, self.y - r.y, self.z - r.z)
    }
}
impl Mul<Point> for D {
    type Output = Point;
    fn mul(self, r: Point) -> Point {
        Point::new(self * r.x, self * r.y, self * r.z)
    }
}
pub fn bounds(points: &[[D; 3]]) -> [[D; 3]; 2] {
    let mut lo = points[0];
    let mut hi = lo;
    for p in points {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    [lo, hi]
}
pub fn integer(n: impl TryInto<i128>) -> D {
    d(n.try_into().ok().unwrap(), 0)
}
