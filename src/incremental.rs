//! Local-space stock depends on the bound shape and machining flag. The
//! assembly DAG always resolves first. A generation names one exact stock
//! input, never a hash. Eviction makes downstream users dirty automatically.
use crate::{
    error::Result,
    fixed::{Affine, Q},
    mesh::{Mesh, Shape},
    scene::{Bounds, Part},
    uv::Atlas,
};
use std::{cell::RefCell, collections::VecDeque};
type Inspection = (Bounds, Q, Q, usize);
struct Stock {
    generation: u64,
    key: Vec<u8>,
    mesh: Mesh,
    cost: usize,
    inspection: Option<(Affine, Inspection)>,
}
#[derive(PartialEq)]
struct Layout {
    config: Vec<u8>,
    local: bool,
    parts: Vec<(u64, String, Affine, usize, usize)>,
}
#[derive(Default)]
struct Cache {
    next: u64,
    stock: VecDeque<Stock>,
    layout: Option<(Layout, Atlas)>,
}
thread_local! {static CACHE:RefCell<Cache>=RefCell::default();}
pub fn clear() {
    CACHE.set(Cache::default());
}

fn independent(shape: &Shape) -> bool {
    match shape {
        Shape::Csg { left, right, .. } => independent(left) && independent(right),
        Shape::Ffd { source, .. } => independent(source),
        Shape::Box { .. }
        | Shape::Cylinder { .. }
        | Shape::Cone { .. }
        | Shape::Sphere { .. }
        | Shape::Extrude { .. }
        | Shape::Lathe { .. }
        | Shape::Loft { .. }
        | Shape::Sweep { route: None, .. }
        | Shape::ParametricSurface { .. }
        | Shape::GeneralizedSweep { .. }
        | Shape::Helix { .. }
        | Shape::Subdiv { .. }
        | Shape::ControlCage { .. } => true,
        _ => false,
    }
}
pub fn stock(
    input: Option<Vec<u8>>,
    shape: &Shape,
    machining: bool,
    build: impl FnOnce() -> Result<Mesh>,
) -> Result<(Mesh, Option<u64>)> {
    let Some(mut key) = input.filter(|k| k.len() <= 1 << 20 && independent(shape)) else {
        return Ok((build()?, None));
    };
    key.push(u8::from(machining));
    if let Some(hit) = CACHE.with_borrow(|c| {
        c.stock
            .iter()
            .find(|s| s.key == key)
            .map(|s| (s.mesh.clone(), Some(s.generation)))
    }) {
        crate::perf::event("stock_hit", 1);
        return Ok(hit);
    }
    let mesh = build()?;
    let cost = key.capacity()
        + size_of_val(mesh.positions.as_slice())
        + size_of_val(mesh.triangles.as_slice())
        + size_of_val(mesh.charts.as_slice())
        + size_of_val(mesh.panel_uv.as_slice())
        + size_of_val(mesh.strips.as_slice())
        + size_of_val(mesh.stitches.as_slice());
    const BUDGET: usize = 64 << 20;
    if cost > BUDGET
        || !mesh.route.is_null()
        || mesh.hair.is_some()
        || mesh.sdf.is_some()
        || mesh.support.is_some()
    {
        return Ok((mesh, None));
    }
    let generation = CACHE.with_borrow_mut(|c| {
        let mut total = cost + c.stock.iter().map(|s| s.cost).sum::<usize>();
        while total > BUDGET || c.stock.len() >= 128 {
            total -= c.stock.pop_front().expect("nonempty").cost;
        }
        c.next = c.next.checked_add(1).expect("stock generation exhausted");
        c.stock.push_back(Stock {
            generation: c.next,
            key,
            mesh: mesh.clone(),
            cost,
            inspection: None,
        });
        c.next
    });
    Ok((mesh, Some(generation)))
}
pub fn inspect(
    generation: Option<u64>,
    world: Affine,
    build: impl FnOnce() -> Result<Inspection>,
) -> Result<Inspection> {
    let Some(id) = generation else { return build() };
    if let Some((_, v)) = CACHE
        .with_borrow(|c| c.stock.iter().find(|s| s.generation == id)?.inspection)
        .filter(|(w, _)| *w == world)
    {
        crate::perf::event("inspection_hit", 1);
        return Ok(v);
    }
    let v = build()?;
    CACHE.with_borrow_mut(|c| {
        if let Some(s) = c.stock.iter_mut().find(|s| s.generation == id) {
            s.inspection = Some((world, v))
        }
    });
    Ok(v)
}

pub fn atlas(
    parts: &mut [Part],
    shapes: &[Shape],
    domains: Vec<String>,
    config: Option<&crate::material::Bake>,
    local: bool,
    versions: &[Option<u64>],
) -> Result<Atlas> {
    let layout = if parts.len() == versions.len()
        && parts.len() <= 128
        && versions.iter().all(Option::is_some)
        && parts.iter().map(|p| p.mesh.triangles.len()).sum::<usize>() <= 65536
    {
        Some(Layout {
            local,
            config: serde_json::to_vec(&(&domains, config)).unwrap(),
            parts: parts
                .iter()
                .zip(versions)
                .map(|(p, v)| (v.unwrap(), p.id.clone(), p.world, p.owner, p.atlas))
                .collect(),
        })
    } else {
        None
    };
    if let Some(key) = &layout
        && let Some(atlas) = CACHE.with_borrow(|c| {
            c.layout
                .as_ref()
                .filter(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
        })
    {
        // Atlas::build consumes the temporary projected charts.
        for p in parts {
            p.mesh.charts = Vec::new();
        }
        crate::perf::event("atlas_hit", 1);
        return Ok(atlas);
    }
    let atlas = Atlas::build(parts, shapes, domains, config, local)?;
    if let Some(key) = layout {
        CACHE.with_borrow_mut(|c| c.layout = Some((key, atlas.clone())));
    }
    Ok(atlas)
}
