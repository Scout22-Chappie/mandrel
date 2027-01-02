//! Mesh-only ingestion. Weld seam copies by exact position in a single node.
use crate::{
    error::{Error, Result},
    fixed::*,
    mesh::Mesh,
    stock::Surface,
};

use serde::Deserialize;
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Uv {
    Preserve,
    Lscm,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    path: PathBuf,
    uv: Option<Uv>,
    node: Option<usize>,
}
fn bad(e: impl std::fmt::Display) -> Error {
    Error::new("invalid_import", e.to_string())
}
#[derive(Default)]
pub(crate) struct Builder {
    mesh: Surface,
    weld: BTreeMap<[Q; 3], u32>,
    preserve: bool,
}
impl Builder {
    pub(crate) fn vertex(&mut self, p: V3) -> Result<u32> {
        if !p.is_finite() {
            return Err(bad(format!("nonfinite position {p}")));
        }
        Ok(*self.weld.entry(p.to_array()).or_insert_with(|| {
            let i = self.mesh.positions.len();
            self.mesh.positions.push(p);
            i as u32
        }))
    }
    pub(crate) fn face(&mut self, ids: [u32; 3], uv: Option<[V2; 3]>) -> Result<()> {
        let [a, b, c] = ids.map(|i| self.mesh.positions[i as usize]);
        let n = (b - a).cross(c - a).try_normalize().ok_or_else(|| {
            Error::new(
                "degenerate_triangle",
                format!("face {} {ids:?}", self.mesh.triangles.len()),
            )
        })?;
        if self.preserve {
            let corners = uv.ok_or_else(|| bad("uv preserve requires TEXCOORD_0 on every face"))?;
            if corners
                .iter()
                .any(|v| !v.is_finite() || v.min_element() < ZERO || v.max_element() > ONE)
            {
                return Err(bad("UV outside unit square"));
            }
            self.mesh.mapped(ids, [n; 3], 0, corners)
        } else {
            self.mesh.triangle(ids, [n; 3])
        }
        Ok(())
    }
    fn obj(&mut self, data: &[u8], fixed: bool) -> Result<()> {
        let (mut vertices, mut uv, mut normals) = (vec![], vec![], 0);
        let mut lines = std::str::from_utf8(data).map_err(bad)?.lines().enumerate();
        if fixed && lines.next() != Some((0, "MOBJ 1 128")) {
            return Err(bad("expected MOBJ 1 128 header"));
        }
        for (line, s) in lines {
            let mut words = s.split('#').next().unwrap().split_whitespace();
            let Some(cmd) = words.next() else { continue };
            let err = || bad(format!("OBJ line {}: {s}", line + 1));
            let fields: Vec<_> = words.collect();
            let xyz = |count| -> Result<Vec<Q>> {
                if fields.len() != count {
                    return Err(err());
                }
                fields
                    .iter()
                    .map(|s| {
                        if fixed {
                            let raw = s.parse::<bnum::types::I256>().map_err(|_| err())?;
                            if Q(raw) == crate::fixed::INVALID
                                || num_bigint::BigInt::from_signed_bytes_le(&raw.to_le_bytes())
                                    .to_string()
                                    != *s
                            {
                                return Err(err());
                            }
                            return Ok(Q(raw));
                        }
                        s.parse::<Q>()
                            .ok()
                            .filter(|x| x.is_finite())
                            .ok_or_else(err)
                    })
                    .collect()
            };
            match cmd {
                "v" => vertices.push(self.vertex(V3::from_array(xyz(3)?.try_into().unwrap()))?),
                "vt" => {
                    let [u, v] = xyz(2)?.try_into().unwrap();
                    if fixed && (!(ZERO..=ONE).contains(&u) || !(ZERO..=ONE).contains(&v)) {
                        return Err(err());
                    }
                    uv.push(V2::new(u, if fixed { ONE - v } else { v }));
                }
                "vn" => {
                    xyz(3)?;
                    normals += 1;
                }
                "f" => {
                    let idx = |s: &str, n: usize| -> Result<usize> {
                        let i = s.parse::<isize>().map_err(|_| err())?;
                        let k = if i < 0 { n as isize + i } else { i - 1 };
                        if k < 0 || k as usize >= n {
                            return Err(err());
                        }
                        Ok(k as usize)
                    };
                    let mut face = vec![];
                    let mut tex = vec![];
                    for field in fields.iter() {
                        let p: Vec<_> = field.split('/').collect();
                        if p.len() > 3 {
                            return Err(err());
                        }
                        face.push(vertices[idx(p[0], vertices.len())?]);
                        if p.len() > 1 && !p[1].is_empty() {
                            tex.push(uv[idx(p[1], uv.len())?]);
                        }
                        if p.len() == 3 {
                            idx(p[2], normals)?;
                        }
                    }
                    if face.len() < 3 || (!tex.is_empty() && tex.len() != face.len()) {
                        return Err(err());
                    }
                    let tris = if face.len() == 3 {
                        vec![[0, 1, 2]]
                    } else {
                        let pp: Vec<_> = face
                            .iter()
                            .map(|&i| self.mesh.positions[i as usize])
                            .collect();
                        let n = (pp[1] - pp[0])
                            .cross(pp[2] - pp[0])
                            .try_normalize()
                            .ok_or_else(err)?;
                        let u = n.any_orthonormal_vector();
                        let v = n.cross(u);
                        crate::stock::triangulate(
                            &pp.iter()
                                .map(|p| V2::new(p.dot(u), p.dot(v)))
                                .collect::<Vec<_>>(),
                        )?
                    };
                    for t in tris {
                        self.face(
                            t.map(|k| face[k as usize]),
                            (!tex.is_empty()).then(|| t.map(|k| tex[k as usize])),
                        )?
                    }
                }
                "g" | "o" | "s" | "mtllib" | "usemtl" => {}
                _ => return Err(err()),
            }
        }
        Ok(())
    }
    fn nanometres(&mut self, data: &[u8], node: Option<usize>) -> Result<()> {
        let asset: crate::integer::Asset = crate::integer::input::parse(data)?;
        asset.inspect()?;
        if self.preserve {
            return Err(bad("integer geometry contains no UVs to preserve"));
        }
        if let Some(i) = node
            && i >= asset.parts.len()
        {
            return Err(bad("missing integer part index"));
        }
        for (i, part) in asset.parts.into_iter().enumerate() {
            if node.is_some_and(|k| k != i) {
                continue;
            }
            let start = u32::try_from(self.mesh.positions.len()).map_err(bad)?;
            let end = self
                .mesh
                .positions
                .len()
                .checked_add(part.vertices_nm.len())
                .ok_or_else(|| bad("vertex count overflow"))?;
            u32::try_from(end).map_err(bad)?;
            self.mesh.positions.extend(
                part.vertices_nm
                    .into_iter()
                    .map(|p| V3::from_array(p.map(q)) / q(1_000_000_000)),
            );
            for f in part.faces {
                self.face(f.map(|j| start + j as u32), None)?;
            }
        }
        Ok(())
    }
    pub(crate) fn next_node(&mut self) {
        self.weld.clear();
    }
}
impl Source {
    pub fn build(&self) -> Result<Mesh> {
        let extension = self
            .path
            .extension()
            .and_then(|x| x.to_str())
            .map(str::to_ascii_lowercase);
        let data = match extension.as_deref() {
            Some("glb" | "gltf" | "stl" | "ply") => crate::studio::exchange::load(&self.path)?,
            _ => crate::script::read(&self.path)?,
        };
        let mut b = Builder {
            preserve: matches!(self.uv, Some(Uv::Preserve)),
            ..Builder::default()
        };
        match extension.as_deref() {
            Some(kind @ ("obj" | "mobj")) if self.node.is_none() => b.obj(&data, kind == "mobj")?,
            Some("mgb" | "glb" | "gltf" | "stl" | "ply") => {
                crate::studio::ingest_mesh(data, self.node, crate::storage::Encoding::Mgb, &mut b)
                    .map_err(|e| {
                    if e.code == "invalid_studio" || e.code == "invalid_container" {
                        bad(e.message)
                    } else {
                        e
                    }
                })?
            }
            Some("json")
                if self
                    .path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|n| n.ends_with(".nm.json")) =>
            {
                b.nanometres(&data, self.node)?
            }
            _ => {
                return Err(bad(
                    "expected .nm.json, .mgb, .glb, .gltf, .ply, .stl, .mobj or .obj (text meshes have no node selector)",
                ));
            }
        }
        let mut mesh = crate::mesh::surface(b.mesh)?;
        if mesh.triangles.is_empty() {
            return Err(bad("empty mesh"));
        }
        mesh.inspect(
            crate::fixed::Affine::IDENTITY,
            crate::fixed::Matrix3::IDENTITY,
        )?;
        crate::edit::intersections(&mesh)?;
        if !b.preserve {
            crate::edit::unwrap(&mut mesh)?
        }
        Ok(mesh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn obj_positions_are_welded_only_on_exact_equality() {
        for offset in ["0", "9007199254740993"] {
            let origin = q(offset.parse::<i64>().unwrap());
            let txt = format!(
                "v {offset} 0 0\nv {offset}.125 0 0\nv {offset}.000 1 0\nv {offset}.1250 0 0\nf -4 -1 -2"
            );
            let mut b = Builder::default();
            b.obj(txt.as_bytes(), false).unwrap();
            assert_eq!(b.mesh.positions.len(), 3);
            assert_eq!(b.mesh.positions[1].x, origin + ONE / q(8));
            assert_eq!(b.mesh.triangles[0].normals, [V3::Z; 3]);
        }
        for txt in ["v 1e-99 0 0", "v NaN 1 1", "v 1 2 3\nf -1 -1 -1"] {
            assert!(Builder::default().obj(txt.as_bytes(), false).is_err());
        }
    }
}
