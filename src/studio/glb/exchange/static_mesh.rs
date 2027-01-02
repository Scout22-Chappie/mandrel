use super::*;
use std::fmt::Write;
#[derive(Default)]
struct Part {
    name: String,
    material: Option<usize>,
    positions: Vec<V3>,
    normals: Vec<V3>,
    uv: Vec<V2>,
    colors: Vec<[Q; 4]>,
    faces: Vec<[usize; 3]>,
}
fn scalar(s: &str, native: bool) -> Result<Q> {
    let x = if native {
        Q(s.parse().map_err(error)?)
    } else {
        s.parse::<Q>().map_err(error)?
    };
    if !x.is_finite() {
        return Err(error("invalid scalar"));
    }
    Ok(x)
}
fn polygon(part: &mut Part, ids: &[usize]) -> Result<()> {
    if ids.len() < 3 || ids.iter().any(|&i| i >= part.positions.len()) {
        return Err(error("invalid polygon indices"));
    }
    let a = part.positions[ids[0]];
    let normal = |b: usize, c: usize| {
        (part.positions[b] - a)
            .cross(part.positions[c] - a)
            .try_normalize()
            .ok_or_else(|| error("degenerate polygon"))
    };
    let n = normal(ids[1], ids[2])?;
    if ids.len() == 3 {
        part.faces.push([ids[0], ids[1], ids[2]])
    } else {
        let u = n.any_orthonormal_vector();
        let v = n.cross(u);
        let pts = ids
            .iter()
            .map(|&i| {
                let p = part.positions[i] - a;
                V2::new(p.dot(u), p.dot(v))
            })
            .collect::<Vec<_>>();
        for t in crate::stock::triangulate(&pts)? {
            part.faces.push(t.map(|i| ids[i as usize]))
        }
    }
    Ok(())
}
fn stream(
    doc: &mut Value,
    bin: &mut Vec<u8>,
    size: usize,
    values: impl Iterator<Item = Q>,
) -> usize {
    let start = bin.len();
    let mut lo = vec![Q::MAX; size];
    let mut hi = vec![-Q::MAX; size];
    for (i, x) in values.enumerate() {
        let j = i % size;
        lo[j] = lo[j].min(x);
        hi[j] = hi[j].max(x);
        bin.extend(x.0.to_le_bytes())
    }
    let len = bin.len() - start;
    let v = push_array(
        doc,
        "bufferViews",
        json!({"buffer":0,"byteOffset":start,"byteLength":len,"target":34962}),
    );
    push_array(
        doc,
        "accessors",
        json!({"bufferView":v,"componentType":FIXED,"count":len/32/size,"type":format!("VEC{size}"),"min":lo,"max":hi}),
    )
}
pub(super) fn import(path: &Path, raw: &[u8], inputs: &mut Inputs) -> Result<Vec<u8>> {
    let mut doc = json!({"asset":{"version":"2.0","generator":crate::PRODUCT},"scene":0,"scenes":[{"nodes":[]}]});
    let mut bin = vec![];
    let parts = match ext(path)? {
        "obj" | "mobj" => obj(path, raw, &mut doc, &mut bin, inputs)?,
        "ply" => vec![ply(raw)?],
        "stl" => vec![stl(raw)?],
        _ => unreachable!(),
    };
    if parts.is_empty() {
        return Err(error("empty mesh"));
    }
    for part in parts {
        let count = part.positions.len();
        if part.faces.is_empty()
            || [part.normals.len(), part.uv.len(), part.colors.len()]
                .into_iter()
                .any(|n| n != 0 && n != count)
        {
            return Err(error("empty faces or partial vertex attributes"));
        }
        let mut attr = json!({"POSITION":stream(&mut doc,&mut bin,3,part.positions.iter().flat_map(|v|v.to_array()))});
        if !part.normals.is_empty() {
            attr["NORMAL"] = json!(stream(
                &mut doc,
                &mut bin,
                3,
                part.normals.iter().flat_map(|v| v.to_array())
            ))
        }
        if !part.uv.is_empty() {
            attr["TEXCOORD_0"] = json!(stream(
                &mut doc,
                &mut bin,
                2,
                part.uv.iter().flat_map(|v| v.to_array())
            ))
        }
        if !part.colors.is_empty() {
            attr["COLOR_0"] = json!(stream(
                &mut doc,
                &mut bin,
                4,
                part.colors.iter().copied().flatten()
            ))
        }
        let start = bin.len();
        for i in part.faces.iter().flatten() {
            bin.extend(u32::try_from(*i).map_err(error)?.to_le_bytes())
        }
        let v = push_array(
            &mut doc,
            "bufferViews",
            json!({"buffer":0,"byteOffset":start,"byteLength":bin.len()-start,"target":34963}),
        );
        let idx = push_array(
            &mut doc,
            "accessors",
            json!({"bufferView":v,"componentType":5125,"count":part.faces.len()*3,"type":"SCALAR"}),
        );
        let mut prim = json!({"attributes":attr,"indices":idx});
        if let Some(m) = part.material {
            prim["material"] = json!(m)
        }
        let mut part = part;
        if part.name.is_empty() {
            part.name = "mesh".into()
        }
        let mesh = push_array(
            &mut doc,
            "meshes",
            json!({"name":part.name,"primitives":[prim]}),
        );
        let node = push_array(&mut doc, "nodes", json!({"name":part.name,"mesh":mesh}));
        push(&mut doc["scenes"][0]["nodes"], json!(node));
    }
    scene::container(doc, bin, true)
}
fn embed(doc: &mut Value, bin: &mut Vec<u8>, data: &[u8]) -> Result<usize> {
    let mime = scene::mime(data)?;
    if !matches!(mime, "image/png" | "image/jpeg") {
        return Err(unsupported("MTL map requires PNG or JPEG"));
    }
    bin.resize(bin.len().next_multiple_of(4), 0);
    let v = push_array(
        doc,
        "bufferViews",
        json!({"buffer":0,"byteOffset":bin.len(),"byteLength":data.len()}),
    );
    bin.extend(data);
    bin.resize(bin.len().next_multiple_of(4), 0);
    let i = push_array(doc, "images", json!({"mimeType":mime,"bufferView":v}));
    Ok(push_array(doc, "textures", json!({"source":i})))
}
const PBR: &str = "pbrMetallicRoughness";
fn mtl(
    path: &Path,
    native: bool,
    doc: &mut Value,
    bin: &mut Vec<u8>,
    names: &mut BTreeMap<String, usize>,
    inputs: &mut Inputs,
) -> Result<()> {
    let text = String::from_utf8(inputs.read(path)?).map_err(error)?;
    let mut mat = None;
    let mut metallic_factors = BTreeSet::new();
    let mut orm = BTreeMap::<usize, [Option<PathBuf>; 3]>::new();
    for (i, line) in text.lines().enumerate() {
        if native && i == 0 {
            if line != "MMTL 1 128" {
                return Err(unsupported("expected MMTL 1 128"));
            }
            continue;
        }
        let mut it = line.split('#').next().unwrap().split_whitespace();
        let Some(k) = it.next() else { continue };
        let val = it.collect::<Vec<_>>().join(" ");
        if k == "newmtl" {
            let id = push_array(
                doc,
                "materials",
                json!({"name":val,(PBR):{"metallicFactor":0,"baseColorFactor":[1,1,1,1]}}),
            );
            if names.insert(val, id).is_some() {
                return Err(error("duplicate material name"));
            }
            mat = Some(id);
            continue;
        }
        let id = mat.ok_or_else(|| error("MTL property before newmtl"))?;
        let m = &mut doc["materials"][id];
        match k {
            "Kd" | "Ke" => {
                let c = val
                    .split_whitespace()
                    .map(|x| scalar(x, native))
                    .collect::<Result<Vec<_>>>()?;
                if c.len() != 3 {
                    return Err(error("expected RGB"));
                }
                if k == "Ke" {
                    m["emissiveFactor"] = json!(c)
                } else {
                    for (j, x) in c.into_iter().enumerate() {
                        m[PBR]["baseColorFactor"][j] = json!(x)
                    }
                }
            }
            "d" | "Tr" => {
                let x = scalar(&val, native)?;
                let alpha = if k == "Tr" { ONE - x } else { x };
                if alpha != ONE {
                    m["alphaMode"] = json!("BLEND")
                }
                m[PBR]["baseColorFactor"][3] = json!(alpha)
            }
            "Pm" | "Pr" => {
                if k == "Pm" {
                    metallic_factors.insert(id);
                }
                m[PBR][if k == "Pm" {
                    "metallicFactor"
                } else {
                    "roughnessFactor"
                }] = json!(scalar(&val, native)?)
            }
            "map_Kd" | "norm" | "map_Bump" | "map_Ke" | "map_Ka" | "map_Pm" | "map_Pr" => {
                let file = relative(path, &val)?;
                if let Some(j) = ["map_Ka", "map_Pr", "map_Pm"]
                    .iter()
                    .position(|op| *op == k)
                {
                    orm.entry(id).or_default()[j] = Some(file);
                    continue;
                }
                let idx = embed(doc, bin, &inputs.read(&file)?)?;
                let m = &mut doc["materials"][id];
                match k {
                    "map_Kd" => m[PBR]["baseColorTexture"] = json!({"index":idx}),
                    "map_Ke" => {
                        if m.get("emissiveFactor").is_none() {
                            m["emissiveFactor"] = json!([1, 1, 1]);
                        }
                        m["emissiveTexture"] = json!({"index":idx})
                    }
                    "map_Bump" if !native => {
                        return Err(unsupported(
                            "ambiguous bump map; use norm for tangent normals",
                        ));
                    }
                    _ => m["normalTexture"] = json!({"index":idx}),
                }
            }
            _ => return Err(unsupported(format!("MTL line {}: {k}", i + 1))),
        }
    }
    for (id, maps) in orm {
        let data = texture::pack(&maps, inputs)?.encode("orm")?;
        let idx = embed(doc, bin, &data)?;
        let m = &mut doc["materials"][id];
        if maps[2].is_some() && !metallic_factors.contains(&id) {
            m[PBR]["metallicFactor"] = json!(1)
        }
        if maps[0].is_some() {
            m["occlusionTexture"] = json!({"index":idx})
        }
        if maps[1].is_some() || maps[2].is_some() {
            m[PBR]["metallicRoughnessTexture"] = json!({"index":idx})
        }
    }
    Ok(())
}
fn obj(
    path: &Path,
    raw: &[u8],
    doc: &mut Value,
    bin: &mut Vec<u8>,
    inputs: &mut Inputs,
) -> Result<Vec<Part>> {
    let native = ext(path)? == "mobj";
    let mut names = BTreeMap::new();
    let mut parts = vec![];
    let mut p = Part {
        name: "mesh".to_owned(),
        ..Part::default()
    };
    let (mut pos, mut uv, mut norm, mut colors) = (vec![], vec![], vec![], vec![]);
    let mut split = BTreeMap::new();
    for (i, line) in std::str::from_utf8(raw).map_err(error)?.lines().enumerate() {
        if i == 0 && native {
            if line != "MOBJ 1 128" {
                return Err(error("MOBJ header"));
            }
            continue;
        }
        let mut it = line.split('#').next().unwrap().split_whitespace();
        let Some(k) = it.next() else { continue };
        let args: Vec<_> = it.collect();
        let fail = || error(format!("OBJ line {}: {line}", i + 1));
        match k {
            "mtllib" => mtl(
                &relative(path, &args.join(" "))?,
                native,
                doc,
                bin,
                &mut names,
                inputs,
            )?,
            "o" | "g" | "usemtl" => {
                if !p.faces.is_empty() {
                    let next = Part {
                        name: p.name.clone(),
                        material: p.material,
                        ..Part::default()
                    };
                    parts.push(std::mem::replace(&mut p, next));
                    split.clear()
                }
                if k == "usemtl" {
                    p.material = Some(*names.get(&args.join(" ")).ok_or_else(fail)?)
                } else {
                    p.name = args.join(" ")
                }
            }
            "v" | "vt" | "vn" => {
                let a = args
                    .iter()
                    .map(|s| scalar(s, native))
                    .collect::<Result<Vec<_>>>()?;
                match (k, a.len()) {
                    ("v", 3 | 6 | 7) => {
                        pos.push(V3::from_slice(&a));
                        colors.push(
                            (a.len() > 3)
                                .then(|| [a[3], a[4], a[5], a.get(6).copied().unwrap_or(ONE)]),
                        )
                    }
                    ("vt", 2) => uv.push(V2::new(a[0], ONE - a[1])),
                    ("vn", 3) => norm.push(V3::from_slice(&a)),
                    _ => return Err(fail()),
                }
            }
            "f" => {
                let mut ids = vec![];
                for field in args {
                    let tokens = field.split('/').collect::<Vec<_>>();
                    let idx = |s: &str, n: usize| -> Result<usize> {
                        let v = s.parse::<i64>().map_err(|_| fail())?;
                        let j = if v < 0 { n as i64 + v } else { v - 1 };
                        if j < 0 || j as usize >= n {
                            return Err(fail());
                        }
                        Ok(j as usize)
                    };
                    if tokens.len() > 3 {
                        return Err(fail());
                    }
                    let a = idx(tokens[0], pos.len())?;
                    let b = tokens
                        .get(1)
                        .filter(|x| !x.is_empty())
                        .map(|s| idx(s, uv.len()))
                        .transpose()?;
                    let c = tokens.get(2).map(|s| idx(s, norm.len())).transpose()?;
                    ids.push(*split.entry((a, b, c)).or_insert_with(|| {
                        p.positions.push(pos[a]);
                        if let Some(b) = b {
                            p.uv.push(uv[b])
                        }
                        if let Some(c) = c {
                            p.normals.push(norm[c])
                        }
                        if let Some(color) = colors[a] {
                            p.colors.push(color)
                        }
                        p.positions.len() - 1
                    }))
                }
                polygon(&mut p, &ids)?
            }
            "s" if !norm.is_empty() || args == ["off"] || args == ["0"] => {}
            _ => return Err(unsupported(format!("OBJ line {}: {k}", i + 1))),
        }
    }
    if !p.faces.is_empty() {
        parts.push(p)
    }
    Ok(parts)
}

fn stl(raw: &[u8]) -> Result<Part> {
    let mut part = Part::default();
    let mut facet = |n: V3, v: [V3; 3]| -> Result<()> {
        let a = part.positions.len();
        part.positions.extend(v);
        polygon(&mut part, &[a, a + 1, a + 2])?;
        let n = if n == V3::ZERO {
            (v[1] - v[0]).cross(v[2] - v[0]).normalize()
        } else {
            n
        };
        part.normals.extend([n; 3]);
        Ok(())
    };
    if raw.len() >= 84 && 84 + word(raw, 80)? * 50 == raw.len() {
        for row in raw[84..].as_chunks::<50>().0 {
            let (vectors, attributes) = row.as_chunks::<12>();
            if attributes != [0, 0] {
                return Err(unsupported("STL facet attributes"));
            }
            let mut v = [V3::ZERO; 4];
            for (p, r) in v.iter_mut().zip(vectors) {
                *p = V3::new(decode(&r[..4])?, decode(&r[4..8])?, decode(&r[8..])?)
            }
            facet(v[0], [v[1], v[2], v[3]])?
        }
    } else {
        let mut lines = std::str::from_utf8(raw)
            .map_err(error)?
            .lines()
            .map(str::trim)
            .filter(|x| !x.is_empty());
        if !lines.next().is_some_and(|l| l.starts_with("solid")) {
            return Err(error("STL header or length mismatch"));
        }
        let xyz = |s: &str, prefix: &str| -> Result<V3> {
            let a = s
                .strip_prefix(prefix)
                .ok_or_else(|| error("STL facet"))?
                .split_whitespace()
                .map(|s| scalar(s, false))
                .collect::<Result<Vec<_>>>()?;
            if a.len() != 3 {
                return Err(error("STL vector"));
            }
            Ok(V3::from_slice(&a))
        };
        loop {
            let row = lines.next().ok_or_else(|| error("missing endsolid"))?;
            if row.starts_with("endsolid") {
                break;
            }
            let n = xyz(row, "facet normal")?;
            if lines.next() != Some("outer loop") {
                return Err(error("expected outer loop"));
            }
            let mut v = [V3::ZERO; 3];
            for p in &mut v {
                *p = xyz(
                    lines.next().ok_or_else(|| error("missing vertex"))?,
                    "vertex",
                )?
            }
            if lines.next() != Some("endloop") || lines.next() != Some("endfacet") {
                return Err(error("invalid STL facet terminator"));
            }
            facet(n, v)?
        }
        if lines.next().is_some() {
            return Err(unsupported("multiple STL solids"));
        }
    }
    Ok(part)
}
fn ply(raw: &[u8]) -> Result<Part> {
    let mut header = raw.split_inclusive(|b| *b == 10);
    let mut start = 0;
    let mut props = vec![];
    let mut vertices = 0;
    let mut faces = 0;
    let mut binary = false;
    let mut end_header = false;
    let mut face_props = None;
    for (i, line) in header.by_ref().enumerate() {
        start += line.len();
        let words = std::str::from_utf8(line)
            .map_err(error)?
            .split_whitespace()
            .collect::<Vec<_>>();
        if i == 0 && words != ["ply"] || i == 1 && words.first() != Some(&"format") {
            return Err(error("expected PLY magic followed by format"));
        }
        match words.as_slice() {
            ["ply"] if i == 0 => {}
            ["format", f, "1.0"] if i == 1 => {
                binary = match *f {
                    "ascii" => false,
                    "binary_little_endian" => true,
                    _ => return Err(unsupported("PLY byte order")),
                }
            }
            ["comment" | "obj_info", ..] => {}
            ["element", "vertex", n] if vertices == 0 => {
                vertices = n.parse::<usize>().map_err(error)?;
                if vertices == 0 {
                    return Err(error("empty PLY vertices"));
                }
            }
            ["property", ty, k] if vertices != 0 && faces == 0 => props.push((*ty, *k)),
            ["element", "face", n] if vertices != 0 && faces == 0 => {
                faces = n.parse::<usize>().map_err(error)?;
                if faces == 0 {
                    return Err(error("empty PLY faces"));
                }
            }
            ["property", "list", a, b, "vertex_indices" | "vertex_index"]
                if faces != 0 && face_props.is_none() =>
            {
                if [*a, *b]
                    .iter()
                    .any(|ty| matches!(*ty, "float" | "float32" | "double" | "float64"))
                {
                    return Err(unsupported("non-integer PLY face index encoding"));
                }
                face_props = Some((*a, *b))
            }
            ["end_header"] => {
                end_header = true;
                break;
            }
            _ => return Err(unsupported(format!("PLY header {words:?}"))),
        }
    }
    if !end_header || vertices == 0 || faces == 0 || vertices > raw.len() || faces > raw.len() {
        return Err(error("invalid PLY header"));
    }
    let mut rest = &raw[start..];
    let mut tokens = if binary {
        ""
    } else {
        std::str::from_utf8(rest).map_err(error)?
    }
    .split_whitespace();
    let mut value = |ty: &str| -> Result<Q> {
        let width = match ty {
            "uchar" | "uint8" => 1,
            "ushort" | "uint16" => 2,
            "uint" | "int" | "int32" | "uint32" | "float" | "float32" => 4,
            "double" | "float64" => 8,
            _ => return Err(unsupported(format!("PLY type {ty}"))),
        };
        if !binary {
            let token = tokens.next().ok_or_else(|| error("truncated PLY"))?;
            return match ty {
                "uchar" | "uint8" => token
                    .parse::<u8>()
                    .map(|n| num(u32::from(n)))
                    .map_err(error),
                "ushort" | "uint16" => token
                    .parse::<u16>()
                    .map(|n| num(u32::from(n)))
                    .map_err(error),
                "uint" | "uint32" => token.parse::<u32>().map(num).map_err(error),
                "int" | "int32" => token.parse::<i32>().map(num).map_err(error),
                _ => scalar(token, false),
            };
        }
        let b = slice(rest, 0, width)?;
        rest = &rest[width..];
        match ty {
            "float" | "float32" => decode(b),
            "double" | "float64" => {
                let bits = u64::from_le_bytes(b.try_into().unwrap());
                let e = (bits >> 52) & 2047;
                let x = Q::from_bits(
                    bits >> 63 != 0,
                    e.max(1) as i32 - 1075,
                    (bits & ((1 << 52) - 1)) | (u64::from(e != 0) << 52),
                );
                if !x.is_finite() || x.bits(52, 1023) != bits && bits != 1 << 63 {
                    return Err(error("inexact PLY binary64"));
                }
                Ok(x)
            }
            "int" | "int32" => Ok(num(i32::from_le_bytes(b.try_into().unwrap()))),
            _ => {
                let mut a = [0; 4];
                a[..width].copy_from_slice(b);
                Ok(num(u32::from_le_bytes(a)))
            }
        }
    };
    let mut part = Part::default();
    let keys = [
        "x", "y", "z", "nx", "ny", "nz", "u", "v", "red", "green", "blue", "alpha",
    ];
    let mut seen = BTreeSet::new();
    let mut layout = vec![];
    for (ty, k) in props {
        let key = match k {
            "s" | "texture_u" => "u",
            "t" | "texture_v" => "v",
            _ => k,
        };
        let j = keys
            .iter()
            .position(|&x| x == key)
            .ok_or_else(|| unsupported(format!("PLY property {k}")))?;
        if !seen.insert(j) {
            return Err(error("duplicate PLY property"));
        }
        layout.push((ty, j))
    }
    for range in [0..3, 3..6, 6..8, 8..11] {
        if (range.start == 0 || range.clone().any(|i| seen.contains(&i)))
            && !range.clone().all(|i| seen.contains(&i))
        {
            return Err(error("incomplete PLY attribute"));
        }
    }
    for _ in 0..vertices {
        let mut a = [ONE; 12];
        for &(ty, j) in &layout {
            let x = value(ty)?;
            a[j] = if j >= 8 {
                match ty {
                    "uchar" | "uint8" => x / num(255),
                    "ushort" | "uint16" => x / num(65535),
                    _ => x,
                }
            } else {
                x
            };
        }
        part.positions.push(V3::from_slice(&a));
        if seen.contains(&3) {
            part.normals.push(V3::from_slice(&a[3..]))
        }
        if seen.contains(&6) {
            part.uv.push(V2::from_slice(&a[6..]))
        }
        if seen.contains(&11) && !seen.contains(&8) {
            return Err(error("PLY alpha without RGB"));
        }
        if seen.contains(&8) {
            part.colors.push(a[8..].try_into().unwrap())
        }
    }
    let (a, b) = face_props.ok_or_else(|| error("missing PLY face indices"))?;
    let mut index = |t| -> Result<usize> {
        let x = value(t)?;
        if x < ZERO || x.fract() != ZERO || x > num(u32::MAX) {
            return Err(error("invalid PLY index"));
        }
        Ok(x.int() as usize)
    };
    for _ in 0..faces {
        let n = index(a)?;
        if n > vertices {
            return Err(error("invalid PLY face length"));
        }
        let ids = (0..n).map(|_| index(b)).collect::<Result<Vec<_>>>()?;
        polygon(&mut part, &ids)?
    }
    if binary && !rest.is_empty() || !binary && tokens.next().is_some() {
        return Err(error("extra PLY data"));
    }
    Ok(part)
}
fn flatten(src: &Source, pkg: &mut Package) -> Result<Vec<Part>> {
    if src.doc["asset"].get("textureContract").is_some() {
        return Err(unsupported(
            "convert linear master to standard GLB before flattening",
        ));
    }
    let mut parts = vec![];
    let mut lost = BTreeSet::new();
    for k in ["animations", "skins", "cameras", "extensions", "extras"] {
        if src.doc.get(k).is_some() {
            lost.insert(k.to_string());
        }
    }
    for (node, n) in array(&src.doc["nodes"])?.iter().enumerate() {
        let Some(mesh) = n.get("mesh") else { continue };
        if n["extensions"].get("EXT_mesh_gpu_instancing").is_some() {
            return Err(unsupported(
                "cannot flatten EXT_mesh_gpu_instancing without expanding instances",
            ));
        }
        let w = src.world(node)?;
        let normal = w.basis.inverse().transpose();
        for (primitive, p) in array(&src.doc["meshes"][number(mesh, "mesh")?]["primitives"])?
            .iter()
            .enumerate()
        {
            let key = Key { node, primitive };
            let g = src.geometry(key, &Changes::new())?;
            let mut part = Part {
                name: n["name"]
                    .as_str()
                    .map_or_else(|| format!("node_{node}"), str::to_owned),
                positions: g
                    .points
                    .iter()
                    .map(|&v| w.transform_point3(v) / num(1000))
                    .collect(),
                faces: g.faces,
                material: p
                    .get("material")
                    .map(|v| number(v, "material"))
                    .transpose()?,
                ..Part::default()
            };
            if w.basis.determinant() < ZERO {
                for t in &mut part.faces {
                    t.swap(1, 2)
                }
            }
            if p.get("targets").is_some() {
                lost.insert("morph targets".to_owned());
            }
            for (k, v) in p["attributes"]
                .as_object()
                .ok_or_else(|| error("attribute map"))?
            {
                if k == "POSITION" {
                    continue;
                }
                let s = src.stream(number(v, "attribute")?)?;
                if s.count != part.positions.len() {
                    return Err(error("attribute count mismatch"));
                }
                match (k.as_str(), s.components) {
                    ("NORMAL", 3) => {
                        for i in 0..s.count {
                            part.normals.push(
                                (normal * V3::from_slice(&s.values(s.row(i))?))
                                    .try_normalize()
                                    .ok_or_else(|| error("zero normal"))?,
                            )
                        }
                    }
                    ("TEXCOORD_0", 2) => {
                        for i in 0..s.count {
                            part.uv.push(V2::from_slice(&s.values(s.row(i))?))
                        }
                    }
                    ("COLOR_0", 3 | 4) => {
                        for i in 0..s.count {
                            let a = s.values(s.row(i))?;
                            part.colors
                                .push([a[0], a[1], a[2], a.get(3).copied().unwrap_or(ONE)])
                        }
                    }
                    _ => {
                        lost.insert(k.clone());
                    }
                }
            }
            parts.push(part)
        }
    }
    if parts.is_empty() {
        return Err(error("no mesh nodes"));
    }
    pkg.loss("hierarchy", "all mesh nodes flattened in world metres, base pose; hierarchy, scenes, sharing and metadata omitted");
    for name in lost {
        let id = match name.as_str() {
            "animations" | "skins" | "cameras" => name.as_str(),
            "morph targets" => "morph_targets",
            "extensions" | "extras" => "metadata",
            _ => "attributes",
        };
        pkg.loss(id, &name)
    }
    Ok(parts)
}

pub(super) fn map_bytes<'a>(src: &'a Source, binding: &Value) -> Result<&'a [u8]> {
    let t = &src.doc["textures"][field(binding, "index")?];
    let binding = t["extensions"]
        .get("KHR_texture_basisu")
        .or_else(|| t["extensions"].get("EXT_texture_webp"))
        .unwrap_or(t);
    let img = &src.doc["images"][field(binding, "source")?];
    let view = &src.doc["bufferViews"][field(img, "bufferView")?];
    slice(src.payload(), offset(view)?, field(view, "byteLength")?)
}
fn clean(s: &str) -> Result<&str> {
    if s.trim().is_empty() || s.contains(['\n', '\r', '#']) {
        return Err(error(format!("invalid OBJ name {s:?}")));
    }
    Ok(s)
}
fn materials(src: &Source, path: &Path, pkg: &mut Package) -> Result<Vec<String>> {
    let mut out = String::new();
    let mut names = vec![];
    for (i, m) in list(&src.doc, "materials")?.iter().enumerate() {
        let name = format!("m{i}_{}", clean(m["name"].as_str().unwrap_or("material"))?);
        writeln!(out, "newmtl {name}").unwrap();
        names.push(name);
        let p = &m[PBR];
        let c = p
            .get("baseColorFactor")
            .map_or(Ok([ONE; 4]), |v| serde_json::from_value(v.clone()))
            .map_err(error)?;
        let e = m
            .get("emissiveFactor")
            .map_or(Ok([ZERO; 3]), |v| serde_json::from_value(v.clone()))
            .map_err(error)?;
        let factor = |k: &str| -> Result<Q> {
            p.get(k).map_or(Ok(ONE), |v| {
                serde_json::from_value(v.clone()).map_err(error)
            })
        };
        writeln!(
            out,
            "Kd {} {} {}\nd {}\nKe {} {} {}\nPm {}\nPr {}",
            c[0].compact(),
            c[1].compact(),
            c[2].compact(),
            c[3].compact(),
            e[0].compact(),
            e[1].compact(),
            e[2].compact(),
            factor("metallicFactor")?.compact(),
            factor("roughnessFactor")?.compact()
        )
        .unwrap();
        for (binding, op, channel) in [
            (&p["baseColorTexture"], "map_Kd", None),
            (&m["normalTexture"], "norm", None),
            (&m["emissiveTexture"], "map_Ke", None),
            (&m["occlusionTexture"], "map_Ka", Some(0)),
            (&p["metallicRoughnessTexture"], "map_Pr", Some(1)),
            (&p["metallicRoughnessTexture"], "map_Pm", Some(2)),
        ] {
            if binding.is_null() {
                continue;
            }
            let bytes = map_bytes(src, binding)?;
            let (data, suffix) = if let Some(c) = channel {
                let mut image = texture::decode_image(bytes)?;
                texture::channel(&mut image, c)?;
                (image.encode("data")?, "png")
            } else if matches!(scene::mime(bytes)?, "image/ktx2" | "image/webp") {
                let image = texture::decode_image(bytes)?;
                (
                    image.encode(if op == "norm" { "normal" } else { "srgb" })?,
                    "png",
                )
            } else {
                (
                    bytes.to_vec(),
                    match scene::mime(bytes)? {
                        "image/png" => "png",
                        "image/jpeg" => "jpg",
                        _ => return Err(unsupported("MTL image encoding")),
                    },
                )
            };
            let file = path.with_extension(format!("{i}.{op}.{suffix}"));
            writeln!(
                out,
                "{op} {}",
                clean(
                    file.file_name()
                        .unwrap()
                        .to_str()
                        .ok_or_else(|| error("filename"))?
                )?
            )
            .unwrap();
            pkg.files.push((file, data))
        }
    }
    if !names.is_empty() {
        pkg.loss("materials", "MTL subset Kd/Ke/d/Pm/Pr/norm and maps only; extensions, samplers, alpha mode, double-sided state and texture modifiers omitted");
        pkg.files
            .push((path.with_extension("mtl"), out.into_bytes()))
    }
    Ok(names)
}
fn text(a: impl IntoIterator<Item = Q>) -> String {
    a.into_iter().map(Q::compact).collect::<Vec<_>>().join(" ")
}
pub(super) fn export(src: Source, path: &Path, mut pkg: Package) -> Result<Package> {
    let parts = flatten(&src, &mut pkg)?;
    let format = ext(path)?;
    let faces: usize = parts.iter().map(|p| p.faces.len()).sum();
    let count: usize = parts.iter().map(|p| p.positions.len()).sum();
    pkg.report["triangles"] = json!(faces);
    if format != "obj" && src.doc.get("materials").is_some() {
        pkg.loss("materials", "materials and textures")
    }
    if format == "stl" {
        pkg.loss(
            "attributes",
            "STL has no units; vertex normals, UVs, colors and object boundaries omitted",
        );
        let mut b = vec![0; 80];
        b.extend(u32::try_from(faces).map_err(error)?.to_le_bytes());
        let mut stats = Precision::default();
        for (id, p) in parts.iter().enumerate() {
            for (j, f) in p.faces.iter().enumerate() {
                let [a, c, d] = f.map(|i| p.positions[i]);
                let n = (c - a)
                    .cross(d - a)
                    .try_normalize()
                    .ok_or_else(|| error("degenerate STL facet"))?;
                for (i, x) in [n, a, c, d].iter().flat_map(|p| p.to_array()).enumerate() {
                    b.extend(stats.encode(x, id, 12 * j + i)?)
                }
                b.extend(0u16.to_le_bytes());
            }
        }
        pkg.report["precision"] = stats.report();
        if stats.changed > 0 {
            pkg.loss("binary32", "STL binary32 rounding")
        }
        return Ok(pkg.finish(path, b));
    }
    let mut out = String::new();
    let ply = format == "ply";
    let names = if ply {
        pkg.loss(
            "attributes",
            "PLY merges object boundaries; decimal double properties may round in readers",
        );
        writeln!(out,"ply\nformat ascii 1.0\nelement vertex {count}\nproperty double x\nproperty double y\nproperty double z").unwrap();
        for (names, has) in [("nx ny nz", 0), ("u v", 1), ("red green blue alpha", 2)] {
            let n = parts
                .iter()
                .filter(|p| [p.normals.len(), p.uv.len(), p.colors.len()][has] != 0)
                .count();
            if n != 0 && n != parts.len() {
                return Err(unsupported(format!("PLY mixed {names} layouts")));
            }
            if n != 0 {
                for k in names.split_whitespace() {
                    writeln!(out, "property double {k}").unwrap()
                }
            }
        }
        writeln!(
            out,
            "element face {faces}\nproperty list uchar uint vertex_indices\nend_header"
        )
        .unwrap();
        vec![]
    } else {
        let m = materials(&src, path, &mut pkg)?;
        if !m.is_empty() {
            writeln!(
                out,
                "mtllib {}",
                clean(
                    path.with_extension("mtl")
                        .file_name()
                        .unwrap()
                        .to_str()
                        .ok_or_else(|| error("filename"))?
                )?
            )
            .unwrap()
        }
        m
    };
    let (mut vi, mut ti, mut ni) = (1, 1, 1);
    let mut indices = String::new();
    let mut bound = false;
    for p in parts {
        if !ply {
            writeln!(out, "o {}", clean(&p.name)?).unwrap();
            if let Some(i) = p.material {
                writeln!(
                    out,
                    "usemtl {}",
                    names.get(i).ok_or_else(|| error("material index"))?
                )
                .unwrap();
                bound = true
            } else if bound {
                return Err(unsupported("OBJ cannot reset a bound material to null"));
            }
        }
        for (i, v) in p.positions.iter().enumerate() {
            if !ply {
                out.push_str("v ")
            }
            out.push_str(&text(v.to_array()));
            if ply {
                if let Some(n) = p.normals.get(i) {
                    write!(out, " {}", text(n.to_array())).unwrap()
                }
                if let Some(t) = p.uv.get(i) {
                    write!(out, " {}", text(t.to_array())).unwrap()
                }
            }
            if let Some(c) = p.colors.get(i) {
                write!(out, " {}", text(*c)).unwrap()
            }
            out.push('\n')
        }
        if !ply {
            for v in &p.uv {
                writeln!(out, "vt {}", text([v.x, ONE - v.y])).unwrap()
            }
            for n in &p.normals {
                writeln!(out, "vn {}", text(n.to_array())).unwrap()
            }
        }
        for f in p.faces {
            if ply {
                let [a, b, c] = f.map(|i| i + vi - 1);
                writeln!(indices, "3 {a} {b} {c}").unwrap()
            } else {
                out.push('f');
                for i in f {
                    write!(out, " {}", i + vi).unwrap();
                    if !p.uv.is_empty() {
                        write!(out, "/{}", i + ti).unwrap()
                    } else if !p.normals.is_empty() {
                        out.push('/')
                    }
                    if !p.normals.is_empty() {
                        write!(out, "/{}", i + ni).unwrap()
                    }
                }
                out.push('\n')
            }
        }
        vi += p.positions.len();
        ti += p.uv.len();
        ni += p.normals.len()
    }
    out.push_str(&indices);
    Ok(pkg.finish(path, out.into_bytes()))
}
