//! Dense little-endian MGB streams. Original elements are copied as bytes,
//! including interleaved attributes. Only new rows undergo conversion.
use super::*;

pub(in crate::studio) struct Stream<'a> {
    pub id: usize,
    bytes: &'a [u8],
    pub stride: usize,
    pub count: usize,
    pub components: usize,
    pub kind: u64,
    pub size: usize,
    pub normalized: bool,
}
impl Source {
    pub(in crate::studio) fn stream(&self, id: usize) -> Result<Stream<'_>> {
        let a = &self.doc["accessors"][id];
        let v = &self.doc["bufferViews"][number(&a["bufferView"], "dense accessor.bufferView")?];
        let kind = number(&a["componentType"], "componentType")? as u64;
        let unit = match kind {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 => 4,
            FIXED => 32,
            _ => return Err(bad(format!("accessor {id}: unsupported component type"))),
        };
        let components = match a["type"].as_str() {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            Some("MAT2") => 4,
            Some("MAT3") => 9,
            Some("MAT4") if kind == self.encoding.kind() => 16,
            _ => return Err(bad(format!("accessor {id}: unsupported layout"))),
        };
        let size = unit * components;
        let normalized = a.get("normalized").map_or(Ok(false), |v| {
            v.as_bool().ok_or_else(|| bad("normalized must be boolean"))
        })?;
        let count = number(&a["count"], "accessor.count")?;
        let stride = v
            .get("byteStride")
            .map_or(Ok(size), |n| number(n, "stride"))?;
        let len = number(&v["byteLength"], "bufferView.byteLength")?;
        let start = offset(v)?;
        let off = offset(a)?;
        if self.bin.is_empty()
            || v["buffer"] != 0
            || self.doc["buffers"][0].get("uri").is_some()
            || v.get("extensions").is_some()
            || a.get("extensions").is_some()
            || a.get("sparse").is_some()
            || (normalized && kind >= 5125)
            || count == 0
            || !(size..=if kind == FIXED { 4096 } else { 252 }).contains(&stride)
            || stride % unit != 0
            || (start + off) % unit.min(4) != 0
            || start + len > number(&self.doc["buffers"][0]["byteLength"], "length")?
            || off + (count - 1) * stride + size > len
        {
            return Err(bad(format!(
                "accessor {id}: invalid bounds, alignment, external, sparse or extended layout; byte copy only"
            )));
        }
        Ok(Stream {
            id,
            bytes: &self.bytes[self.bin.start + start + off..self.bin.start + start + len],
            stride,
            count,
            components,
            kind,
            size,
            normalized,
        })
    }
    pub(in crate::studio) fn attributes(
        &self,
        key: Key,
        count: usize,
    ) -> Result<BTreeMap<String, Stream<'_>>> {
        let (_, primitive) = self.binding(key)?;
        let mut streams = BTreeMap::new();
        let mut add = |path: String, v: &Value| -> Result<()> {
            for (name, id) in v.as_object().ok_or_else(|| bad("expected attribute map"))? {
                if name.contains(['/', '~']) {
                    return Err(bad(
                        "attribute name cannot contain JSON pointer metacharacters",
                    ));
                }
                let s = self.stream(number(id, "attribute")?)?;
                if s.count != count {
                    return Err(bad(format!("{path}/{name} count differs from POSITION")));
                }
                streams.insert(format!("{path}/{name}"), s);
            }
            Ok(())
        };
        add("/attributes".into(), &primitive["attributes"])?;
        if let Some(targets) = primitive.get("targets") {
            for (i, t) in array(targets)?.iter().enumerate() {
                add(format!("/targets/{i}"), t)?
            }
        }
        Ok(streams)
    }
}
type Streams<'a> = BTreeMap<String, Stream<'a>>;
impl Stream<'_> {
    pub fn row(&self, i: usize) -> &[u8] {
        let at = i * self.stride;
        &self.bytes[at..at + self.size]
    }
    pub fn vertex<'a>(&'a self, i: usize, path: &str, added: &'a [Vertex]) -> &'a [u8] {
        if i < self.count {
            self.row(i)
        } else {
            &added[i - self.count].rows[path]
        }
    }
    pub fn edited<'a>(
        &'a self,
        i: usize,
        path: &str,
        added: &'a [Vertex],
        patch: Option<&'a Patch>,
    ) -> &'a [u8] {
        match patch.and_then(|c| c.rows.get(path)).and_then(|r| r.get(&i)) {
            Some(row) => row,
            None => self.vertex(i, path, added),
        }
    }
    pub fn is_continuous(&self) -> bool {
        self.kind == FIXED
    }
    pub fn continuous(&self, components: usize) -> Result<()> {
        if !self.is_continuous() || self.components != components {
            return Err(bad(format!(
                "accessor {}: expected {components} real components",
                self.id
            )));
        }
        Ok(())
    }
    pub(in crate::studio) fn position_mm(&self, id: usize) -> Result<V3> {
        // POSITION has already passed continuous(3). Unit conversion by an
        // integer is exact on the Q numerator; no 512-bit product or rounding.
        let row = self.row(id);
        let component = |offset: usize| -> Result<Q> {
            use bnum::{cast::As, types::I256};
            let raw = I256::from_le_bytes(row[offset..offset + 32].try_into().unwrap());
            if raw == I256::MIN {
                return Err(bad(format!("nonfinite accessor {}", self.id)));
            }
            raw.checked_mul(1000u32.as_::<I256>())
                .map(Q)
                .ok_or_else(|| bad(format!("POSITION {id} outside millimetre range")))
        };
        let p = V3::new(component(0)?, component(32)?, component(64)?);
        if !p.is_finite() {
            return Err(bad(format!("POSITION {id} outside millimetre range")));
        }
        Ok(p)
    }
    pub fn values(&self, row: &[u8]) -> Result<Vec<Q>> {
        self.scalars(row).collect()
    }
    fn scalars<'b>(&'b self, row: &'b [u8]) -> impl Iterator<Item = Result<Q>> + 'b {
        row.chunks(self.size / self.components).map(|bytes| {
            let (x, scale) = match self.kind {
                5120 => (num(bytes[0] as i8), num(127)),
                5121 => (num(bytes[0]), num(255)),
                5122 => (
                    num(i16::from_le_bytes(bytes.try_into().unwrap())),
                    num(32767),
                ),
                5123 => (
                    num(u16::from_le_bytes(bytes.try_into().unwrap())),
                    num(65535),
                ),
                5125 => (num(u32::from_le_bytes(bytes.try_into().unwrap())), ONE),
                FIXED => (
                    Q(bnum::types::I256::from_le_bytes(bytes.try_into().unwrap())),
                    ONE,
                ),
                _ => unreachable!(),
            };
            if !x.is_finite() {
                return Err(bad(format!("nonfinite accessor {}", self.id)));
            }
            Ok(if self.normalized {
                (x / scale).max(-ONE)
            } else {
                x
            })
        })
    }
    pub(in crate::studio) fn pack(&self, data: &[Q]) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.size);
        for &x in data {
            match self.kind {
                5121 => out.push(
                    (x * if self.normalized { num(255) } else { ONE })
                        .round()
                        .int() as u8,
                ),
                5123 => out.extend(
                    ((x * if self.normalized { num(65535) } else { ONE })
                        .round()
                        .int() as u16)
                        .to_le_bytes(),
                ),
                FIXED => out.extend(x.0.to_le_bytes()),
                _ => unreachable!(),
            }
        }
        out
    }
}
pub(in crate::studio) struct SkinSet<'a> {
    joint: (&'a str, &'a Stream<'a>),
    weight: (&'a str, &'a Stream<'a>),
}
pub(in crate::studio) fn skin_sets<'a>(streams: &'a Streams<'a>) -> Result<Vec<SkinSet<'a>>> {
    let mut sets = Vec::new();
    let count = streams
        .keys()
        .filter(|p| p.starts_with("/attributes/JOINTS_"))
        .count();
    if streams
        .keys()
        .filter(|p| p.starts_with("/attributes/WEIGHTS_"))
        .count()
        != count
    {
        return Err(bad("unpaired JOINTS/WEIGHTS"));
    }
    let mut kind = None;
    for k in 0..count {
        let (Some((jp, j)), Some((wp, w))) = (
            streams.get_key_value(&format!("/attributes/JOINTS_{k}")),
            streams.get_key_value(&format!("/attributes/WEIGHTS_{k}")),
        ) else {
            return Err(bad("expected contiguous JOINTS/WEIGHTS sets"));
        };
        if j.components != 4
            || w.components != 4
            || j.normalized
            || !matches!(j.kind, 5121 | 5123)
            || !(w.is_continuous() || w.normalized && matches!(w.kind, 5121 | 5123))
            || kind.is_some_and(|pair| pair != (j.kind, w.kind))
        {
            return Err(bad(
                "expected consistent unsigned VEC4 joints and FLOAT or normalized unsigned VEC4 weights",
            ));
        }
        kind = Some((j.kind, w.kind));
        sets.push(SkinSet {
            joint: (jp, j),
            weight: (wp, w),
        });
    }
    Ok(sets)
}
fn read_influences(
    sets: &[SkinSet<'_>],
    added: &[Vertex],
    patch: Option<&Patch>,
    id: usize,
    result: &mut Vec<(usize, Q)>,
) -> Result<Q> {
    result.clear();
    let mut total = ZERO;
    for set in sets {
        let (jp, joints) = set.joint;
        let (wp, weights) = set.weight;
        for (joint, weight) in joints
            .scalars(joints.edited(id, jp, added, patch))
            .zip(weights.scalars(weights.edited(id, wp, added, patch)))
        {
            let (j, w) = (joint?, weight?);
            if !(ZERO..=ONE).contains(&w) {
                return Err(bad(format!("invalid weight at {id}")));
            }
            if w > ZERO {
                result.push((j.int() as usize, w));
                total += w;
            }
        }
    }
    if (total - ONE).abs() > (num(1) / num(1000)) {
        return Err(bad(format!("vertex {id}: skin weights sum to {total}")));
    }
    Ok(total)
}
pub(super) fn influences(
    sets: &[SkinSet<'_>],
    added: &[Vertex],
    patch: Option<&Patch>,
    id: usize,
    result: &mut Vec<(usize, Q)>,
) -> Result<()> {
    let total = read_influences(sets, added, patch, id, result)?;
    for (_, w) in result {
        *w /= total
    }
    Ok(())
}
// Use the same canonical decimal convention as the input parser. Retain
// each row's integer sum as its denominator, including imperfectly
// normalized source weights. Only round the final cumulative boundaries.
fn integer_weights(
    rows: [Vec<(usize, u64)>; 3],
    bary: V3,
    unit: u64,
    n: usize,
    discarded: &mut Q,
) -> Vec<(usize, Q)> {
    use num_bigint::BigUint;
    use num_traits::ToPrimitive;
    let sums = rows
        .each_ref()
        .map(|row| row.iter().map(|p| p.1).sum::<u64>());
    let factors = bary.to_array().map(|v| {
        let text = v.compact();
        let (whole, frac) = text.split_once('.').unwrap_or((&text, ""));
        let value = format!("{whole}{frac}").parse::<BigUint>().unwrap();
        value * BigUint::from(10u8).pow(39 - frac.len() as u32)
    });
    let mut weights = BTreeMap::<usize, BigUint>::new();
    for (i, row) in rows.into_iter().enumerate() {
        let scale = &factors[i] * sums[(i + 1) % 3] * sums[(i + 2) % 3];
        for (joint, value) in row {
            *weights.entry(joint).or_default() += &scale * value;
        }
    }
    let mut ranked: Vec<_> = weights.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let omitted = ranked.iter().skip(n).map(|p| &p.1).sum::<BigUint>();
    ranked.resize(n, (0, BigUint::ZERO));
    let total = ranked.iter().map(|p| &p.1).sum::<BigUint>();
    if omitted != BigUint::ZERO {
        let lost = ((&omitted << 128usize) + (&total + &omitted - 1u8)) / (&total + &omitted);
        *discarded = Q(bnum::types::I256::from_le_slice(
            &num_bigint::BigInt::from(lost).to_signed_bytes_le(),
        )
        .unwrap());
    } else {
        *discarded = ZERO;
    }
    let mut cumulative = BigUint::ZERO;
    let mut previous = 0;
    ranked
        .into_iter()
        .map(|(joint, w)| {
            cumulative += w;
            let next = ((&cumulative * unit + (&total >> 1usize)) / &total)
                .to_u64()
                .unwrap();
            let code = next - previous;
            previous = next;
            (if code == 0 { 0 } else { joint }, num(code) / num(unit))
        })
        .collect()
}
// A convex UV combination must stay in its chart, even on a constant
// coordinate at a seam. Rounding each product separately can add one ULP.
fn interpolate_uv(
    s: &Stream<'_>,
    patch: &Patch,
    path: &str,
    face: [usize; 3],
    bary: V3,
) -> Result<[Q; 2]> {
    use bnum::{cast::As, types::I512};
    let mut sums = [I512::default(); 2];
    for (i, w) in face.into_iter().zip(bary.to_array()) {
        if w == ZERO {
            continue;
        }
        let row = s.edited(i, path, &patch.topology.added, Some(patch));
        for (sum, x) in sums.iter_mut().zip(s.scalars(row)) {
            *sum += w.0.as_::<I512>() * x?.0.as_::<I512>();
        }
    }
    Ok(sums.map(|sum| {
        let magnitude = (sum.abs() + MID.0.as_::<I512>()) >> 128u32;
        Q(if sum.is_negative() {
            -magnitude
        } else {
            magnitude
        }
        .as_())
    }))
}
pub(in crate::studio) fn transfer(
    streams: &Streams<'_>,
    patch: &Patch,
    face: [usize; 3],
    bary: V3,
    discarded: &mut Q,
) -> Result<BTreeMap<String, Vec<u8>>> {
    let added = &patch.topology.added;
    let mut rows = BTreeMap::new();
    let sets = skin_sets(streams)?;
    if let Some(k) =
        (0..3).find(|&k| bary[k] == ONE && bary[(k + 1) % 3] == ZERO && bary[(k + 2) % 3] == ZERO)
    {
        // Duplicating a seam or an extrusion corner must not reorder joints,
        // normalize directions or requantize any source row.
        for (path, stream) in streams {
            if path != POSITION {
                rows.insert(
                    path.clone(),
                    stream.edited(face[k], path, added, Some(patch)).to_vec(),
                );
            }
        }
        *discarded = ZERO;
        return Ok(rows);
    }
    if !sets.is_empty() {
        let mut values = vec![];
        let unit = match streams["/attributes/WEIGHTS_0"].kind {
            5121 => 255u64,
            5123 => 65535u64,
            _ => 0,
        };
        let ranked = if unit != 0 {
            let mut rows = std::array::from_fn(|_| Vec::new());
            for (row, i) in rows.iter_mut().zip(face) {
                read_influences(&sets, added, Some(patch), i, &mut values)?;
                row.extend(
                    values
                        .iter()
                        .map(|&(j, w)| (j, (w * num(unit)).round().int() as u64)),
                );
            }
            integer_weights(rows, bary, unit, 4 * sets.len(), discarded)
        } else {
            let mut weights = BTreeMap::new();
            for (i, factor) in face.into_iter().zip(bary.to_array()) {
                if factor == ZERO {
                    continue;
                }
                influences(&sets, added, Some(patch), i, &mut values)?;
                for &(joint, w) in &values {
                    *weights.entry(joint).or_insert(ZERO) += w * factor;
                }
            }
            let mut ranked: Vec<_> = weights.into_iter().collect();
            ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            *discarded = ranked.iter().skip(4 * sets.len()).map(|p| p.1).sum();
            ranked.resize(4 * sets.len(), (0, ZERO));
            let sum = ranked.iter().map(|p| p.1).sum::<Q>();
            for (j, w) in &mut ranked {
                *w /= sum;
                if *w == ZERO {
                    *j = 0
                }
            }
            ranked
        };
        for (k, chunk) in ranked.as_chunks::<4>().0.iter().enumerate() {
            for (name, data) in [
                ("JOINTS", chunk.map(|p| num(p.0))),
                ("WEIGHTS", chunk.map(|p| p.1)),
            ] {
                let path = format!("/attributes/{name}_{k}");
                rows.insert(path.clone(), streams[&path].pack(&data));
            }
        }
    }
    for (path, s) in streams {
        if path == POSITION || rows.contains_key(path) {
            continue;
        }
        let name = path.rsplit('/').next().unwrap();
        let morph = path.starts_with("/targets/");
        if !morph && name.starts_with('_') {
            // Opaque data: choose the closest barycentric corner. Never
            // interpolate integer labels or reinterpret application payloads.
            let i = face
                .into_iter()
                .zip(bary.to_array())
                .max_by_key(|&(id, w)| (w, std::cmp::Reverse(id)))
                .unwrap()
                .0;
            rows.insert(path.clone(), s.edited(i, path, added, Some(patch)).to_vec());
            continue;
        }
        let accepted = if morph {
            matches!(name, "POSITION" | "NORMAL" | "TANGENT")
                && s.components == 3
                && s.is_continuous()
        } else {
            match name {
                "NORMAL" => s.components == 3 && s.is_continuous(),
                "TANGENT" => s.components == 4 && s.is_continuous(),
                _ => {
                    (name.starts_with("COLOR_") && matches!(s.components, 3 | 4)
                        || name.starts_with("TEXCOORD_") && s.components == 2)
                        && (s.is_continuous() || s.normalized && matches!(s.kind, 5121 | 5123))
                }
            }
        };
        if !accepted {
            return Err(bad(format!(
                "no transfer rule for {path}, accessor {}",
                s.id
            )));
        }
        if !morph && name.starts_with("TEXCOORD_") {
            let uv = interpolate_uv(s, patch, path, face, bary)?;
            rows.insert(path.clone(), s.pack(&uv));
            continue;
        }
        let mut data = [ZERO; 4];
        for (i, factor) in face.into_iter().zip(bary.to_array()) {
            if factor == ZERO {
                continue;
            }
            let values = s.scalars(s.edited(i, path, added, Some(patch)));
            for (k, x) in values.enumerate() {
                let x = x?;
                if k == 3 && !morph && name == "TANGENT" {
                    if x.abs() != ONE || (data[k] != ZERO && data[k] != x) {
                        return Err(bad(
                            "cannot interpolate invalid or opposite tangent handedness",
                        ));
                    }
                    data[k] = x;
                } else {
                    data[k] += factor * x;
                }
            }
        }
        if !morph && matches!(name, "NORMAL" | "TANGENT") {
            let mut direction = V3::from_slice(&data);
            // The sorted stream map writes the base normal before the tangent.
            // Normalizing both independently does not preserve orthogonality.
            if name == "TANGENT"
                && let Some(row) = rows.get("/attributes/NORMAL")
            {
                let n = streams["/attributes/NORMAL"].values(row)?;
                direction = direction.reject_from_normalized(V3::from_slice(&n));
            }
            let n = direction
                .try_normalize()
                .ok_or_else(|| bad("degenerate interpolated direction"))?;
            data[..3].copy_from_slice(&n.to_array());
        }
        rows.insert(path.clone(), s.pack(&data[..s.components]));
    }
    Ok(rows)
}

#[cfg(test)]
mod quantization {
    use super::*;

    #[test]
    fn fillet_uv_chart_extrema_survive_halfway_rounding() {
        let x = ONE + Q::ULP;
        let mut bytes = Vec::new();
        for y in [x, -x] {
            for value in [y, -y, y, -y] {
                bytes.extend(value.0.to_le_bytes());
            }
        }
        let stream = Stream {
            id: 0,
            bytes: &bytes,
            stride: 64,
            count: 4,
            components: 2,
            kind: FIXED,
            size: 64,
            normalized: false,
        };
        for (i, p) in [(0, x), (2, -x)] {
            assert_eq!(
                interpolate_uv(
                    &stream,
                    &Patch::default(),
                    "/attributes/TEXCOORD_0",
                    [i, i + 1, i],
                    V3::new(MID, MID, ZERO)
                )
                .unwrap(),
                [p, -p]
            );
        }
    }

    #[test]
    fn normalized_rows_round_once_across_the_entire_palette() {
        for unit in [255u64, 65535] {
            for i in 0i128..=1000 {
                let p = num(i) / num(1000);
                let bary = V3::new(p, ONE - p, ZERO);
                let rows = [vec![(1, unit)], vec![(2, unit)], vec![(3, unit)]];
                let mut lost = INVALID;
                let a = integer_weights(rows.clone(), bary, unit, 4, &mut lost);
                assert_eq!(lost, ZERO);
                let b = integer_weights(
                    [rows[1].clone(), rows[2].clone(), rows[0].clone()],
                    V3::new(ONE - p, ZERO, p),
                    unit,
                    4,
                    &mut lost,
                );
                assert_eq!(a, b);
                let codes = a
                    .iter()
                    .map(|p| (p.1 * num(unit)).round().int())
                    .collect::<Vec<_>>();
                assert_eq!(codes.iter().sum::<i128>(), i128::from(unit));
                assert_eq!(codes[0], (i.max(1000 - i) * i128::from(unit) + 500) / 1000);
            }
            let mut lost = INVALID;
            let a = integer_weights(
                [vec![(1, unit)], vec![(2, unit)], vec![(3, unit)]],
                V3::new(MID, MID, ZERO),
                unit,
                1,
                &mut lost,
            );
            assert_eq!(a, vec![(1, ONE)]);
            assert_eq!(lost, MID);
        }
    }
}
