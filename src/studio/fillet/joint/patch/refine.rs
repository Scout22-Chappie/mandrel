//! Replay the geometric bisections in each attribute chart. The cache is
//! keyed by real row indices: a split on a seam deliberately produces two
//! independent UV/skin/morph rows at a common geometric sample.
use super::*;

struct Chart<'a> {
    plan: &'a mut Plan,
    copies: &'a mut Vec<usize>,
    first: usize,
    cache: BTreeMap<[usize; 2], usize>,
}
struct Samples<'a> {
    first: usize,
    solution: &'a corner::Solution,
    splits: BTreeMap<usize, [usize; 2]>,
}
impl Chart<'_> {
    fn row(
        &mut self,
        s: &Samples<'_>,
        seed: Tri,
        rows: Tri,
        id: usize,
        memo: &mut BTreeMap<usize, usize>,
    ) -> Result<usize> {
        if let Some(i) = seed.iter().position(|&v| v == id) {
            return Ok(rows[i]);
        }
        if let Some(&v) = memo.get(&id) {
            return Ok(v);
        }
        let &[a, b] = s
            .splits
            .get(&id)
            .ok_or_else(|| conflict("adaptive sample leaves its source chart"))?;
        let i = self.row(s, seed, rows, a, memo)?;
        let j = self.row(s, seed, rows, b, memo)?;
        let edge = [i.min(j), i.max(j)];
        let v = *self.cache.entry(edge).or_insert_with(|| {
            let idx = id - s.first;
            let row = self.first + self.plan.added.len();
            self.copies.push(idx);
            self.plan
                .added
                .push((s.solution.patch.added[idx].0, [i, j, i], [MID, MID, ZERO]));
            row
        });
        memo.insert(id, v);
        Ok(v)
    }
    fn emit(&mut self, s: &Samples<'_>, seed: Tri, rows: Tri, f: Tri) -> Result<()> {
        let mut memo = BTreeMap::new();
        let mut tri = [0; 3];
        for i in 0..3 {
            tri[i] = self.row(s, seed, rows, f[i], &mut memo)?;
        }
        self.plan.triangles.push(tri);
        Ok(())
    }
}
impl Partition<'_> {
    pub(super) fn refine(
        &mut self,
        g: &Geometry,
        d: &Disk<'_>,
        solution: &corner::Solution,
    ) -> Result<BTreeMap<usize, std::ops::Range<usize>>> {
        let mut replacements = BTreeMap::new();
        if solution.splits.is_empty() {
            return Ok(replacements);
        }
        let samples = Samples {
            first: g.points.len(),
            solution,
            splits: solution
                .splits
                .iter()
                .map(|&[a, b, v]| (v, [a, b]))
                .collect(),
        };
        let mut charts: Vec<_> = self
            .plans
            .iter_mut()
            .zip(&mut self.copies)
            .zip(&self.a.ranges)
            .map(|((plan, copies), r)| Chart {
                plan,
                copies,
                first: r.vertex_count,
                cache: BTreeMap::new(),
            })
            .collect();
        for chart in &mut charts {
            chart.plan.triangles.clear();
        }
        for (&face, &parent) in solution.patch.faces.iter().zip(&solution.parents) {
            let (part, rows) = self.owners[parent];
            charts[part].emit(&samples, self.patch.faces[parent], rows, face)?;
        }
        let neighbours = solution.neighbours(g, d)?;
        for (id, children) in &neighbours {
            let (part, local) = self.a.face(*id);
            let chart = &mut charts[part];
            chart.plan.remove.insert(local);
            let rows = self.a.g.faces[*id].map(|v| v - self.a.ranges[part].first_vertex);
            let begin = chart.plan.triangles.len();
            for &f in children {
                chart.emit(&samples, g.faces[*id], rows, f)?;
            }
            replacements.insert(*id, begin..chart.plan.triangles.len());
        }
        Ok(replacements)
    }
}
