use crate::fixed::{Affine, Q, V3, ZERO};
use crate::{
    error::Result,
    gpu_fixed::{Wide, pack, rows},
};
use crate::{
    mesh::Mesh,
    scene::{Part, Scene},
};

// A threaded, depth-first BVH. A missed node jumps directly to the next
// sibling, so an HLSL ray never needs a fixed-size traversal stack.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Node<T = Q> {
    min: [T; 3],
    skip: u32,
    max: [T; 3],
    first: u32,
    count: u32,
    pad: [u32; 3],
}
impl Node {
    fn upload(self) -> Result<Node<Wide>> {
        Ok(Node {
            min: pack(self.min)?,
            skip: self.skip,
            max: pack(self.max)?,
            first: self.first,
            count: self.count,
            pad: self.pad,
        })
    }
}

#[repr(C)]
pub struct Primitive<T = Q> {
    p: [T; 3],
    part: u32,
    b: [T; 3],
    face: u32,
    c: [T; 3],
    transparent: u32,
}
impl Primitive {
    fn upload(self) -> Result<Primitive<Wide>> {
        Ok(Primitive {
            p: pack(self.p)?,
            part: self.part,
            b: pack(self.b)?,
            face: self.face,
            c: pack(self.c)?,
            transparent: self.transparent,
        })
    }
}

pub struct Tree<T = Q> {
    pub nodes: Vec<Node<T>>,
    pub primitives: Vec<Primitive<T>>,
    pub roots: Vec<u32>,
    pub high_root: u32,
    pub high_normals: Vec<[[T; 3]; 3]>,
}

impl Tree {
    pub fn build_scene(scene: &Scene) -> Result<Tree<Wide>> {
        let _perf = crate::perf::span("bake_bvh_ns");
        let mut tree = Self {
            nodes: Vec::new(),
            primitives: Vec::new(),
            roots: vec![0; scene.parts.len()],
            high_root: 0,
            high_normals: Vec::new(),
        };
        for (id, p) in scene.parts.iter().enumerate() {
            if p.mesh.hair.is_some() {
                continue;
            }
            let first = tree.primitives.len();
            tree.insert(
                id,
                p,
                &p.mesh,
                false,
                scene.materials[p.material].translucent(),
                scene.bake_world(p),
            );
            // Local-space boxes overlap at the origin. Self-only rays
            // traverse exactly one threaded tree, even for large assemblies.
            if scene.local_maps {
                tree.roots[id] = tree.nodes.len() as u32;
                tree.build(first, tree.primitives.len());
            }
        }
        let low = tree.primitives.len();
        if !scene.local_maps {
            tree.build(0, low);
        }
        tree.high_root = tree.nodes.len() as u32;
        for (id, p) in scene.parts.iter().enumerate() {
            if let Some(high) = &p.high {
                tree.insert(id, p, &high.mesh, true, false, p.world);
            }
        }
        if tree.primitives.len() > low {
            tree.build(low, tree.primitives.len());
        }
        Ok(Tree {
            nodes: tree
                .nodes
                .into_iter()
                .map(Node::upload)
                .collect::<Result<_>>()?,
            primitives: tree
                .primitives
                .into_iter()
                .map(Primitive::upload)
                .collect::<Result<_>>()?,
            high_normals: tree
                .high_normals
                .into_iter()
                .map(rows)
                .collect::<Result<_>>()?,
            roots: tree.roots,
            high_root: tree.high_root,
        })
    }

    fn insert(
        &mut self,
        id: usize,
        part: &Part,
        mesh: &Mesh,
        high: bool,
        transparent: bool,
        world: Affine,
    ) {
        let positions: Vec<_> = mesh
            .positions
            .iter()
            .map(|&p| world.transform_point3(p).to_array())
            .collect();
        self.primitives.reserve(mesh.triangles.len());
        for tri in &mesh.triangles {
            let mut indices = tri.indices;
            let mut normals = tri.normals;
            if part.parity < ZERO {
                indices.swap(1, 2);
                normals.swap(1, 2);
            }
            let [p, b, c] = indices.map(|i| positions[i as usize]);
            let face = if high {
                self.high_normals
                    .push(normals.map(|n| (part.normal_matrix * n).normalize().to_array()));
                self.high_normals.len() - 1
            } else {
                self.primitives.len()
            };
            self.primitives.push(Primitive {
                p,
                part: id as u32,
                b,
                c,
                face: face as u32,
                transparent: u32::from(transparent),
            });
        }
    }

    fn build(&mut self, first: usize, end: usize) {
        let triangles = &mut self.primitives[first..end];
        let mut min = V3::splat(Q::MAX);
        let mut max = V3::splat(-Q::MAX);
        for tri in &*triangles {
            let [a, b, c] = [tri.p, tri.b, tri.c].map(V3::from_array);
            min = min.min(a).min(b).min(c);
            max = max.max(a).max(b).max(c);
        }
        let count = triangles.len();
        let index = self.nodes.len();
        self.nodes.push(Node {
            min: min.to_array(),
            max: max.to_array(),
            first: first as u32,
            count: if count <= 4 { count as u32 } else { 0 },
            ..Default::default()
        });
        if count > 4 {
            let axis = (max - min).max_position();
            let center = |t: &Primitive| t.p[axis] + t.b[axis] + t.c[axis];
            triangles.select_nth_unstable_by(count / 2, |a, b| {
                center(a).cmp(&center(b)).then(a.face.cmp(&b.face))
            });
            let mid = first + count / 2;
            self.build(first, mid);
            self.build(mid, end);
        }
        self.nodes[index].skip = self.nodes.len() as u32;
    }
}
