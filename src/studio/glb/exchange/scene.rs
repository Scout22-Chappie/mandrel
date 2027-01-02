use super::*;
use std::borrow::Cow;
pub(super) fn container(mut doc: Value, mut data: Vec<u8>, native: bool) -> Result<Vec<u8>> {
    doc["buffers"] = json!([{"byteLength":data.len()}]);
    let mut h = if native {
        Encoding::Mgb.header(doc)?
    } else {
        serde_json::to_vec(&doc).map_err(error)?
    };
    h.resize(h.len().next_multiple_of(4), b' ');
    data.resize(data.len().next_multiple_of(4), 0);
    let n = data.len();
    let len = u32::try_from(28 + h.len() + n).map_err(error)?;
    data.resize(len as usize, 0);
    data.copy_within(0..n, 28 + h.len());
    let mut header = if native {
        b"MGB\0".to_vec()
    } else {
        b"glTF".to_vec()
    };
    for x in [if native { 1 } else { 2 }, len, h.len() as u32, 0x4e4f534a] {
        header.extend(x.to_le_bytes())
    }
    header.extend(h);
    header.extend((n as u32).to_le_bytes());
    header.extend(b"BIN\0");
    data[..header.len()].copy_from_slice(&header);
    Ok(data)
}
fn uri(path: &Path, v: &Value, inputs: &mut Inputs) -> Result<Vec<u8>> {
    let text = v.as_str().ok_or_else(|| error("expected URI"))?;
    if let Some(s) = text.strip_prefix("data:") {
        let (_, s) = s
            .split_once(";base64,")
            .ok_or_else(|| unsupported("non-base64 data URI"))?;
        let mut data = vec![];
        if s.len() % 4 != 0 {
            return Err(error("invalid base64 length"));
        }
        data.reserve_exact(s.len() / 4 * 3);
        for (i, part) in s.as_bytes().as_chunks::<4>().0.iter().enumerate() {
            let mut x = 0u32;
            let mut pad = 0;
            for (j, &b) in part.iter().enumerate() {
                if pad != 0 && b != b'=' {
                    return Err(error("base64 padding"));
                }
                let v = match b {
                    b'A'..=b'Z' => b - b'A',
                    b'a'..=b'z' => b - b'a' + 26,
                    b'0'..=b'9' => b - b'0' + 52,
                    b'+' => 62,
                    b'/' => 63,
                    b'=' if j >= 2 && i + 1 == s.len() / 4 => {
                        pad += 1;
                        0
                    }
                    _ => return Err(error("invalid base64")),
                };
                x = x << 6 | u32::from(v);
            }
            if x & ((1 << (pad * 8)) - 1) != 0 {
                return Err(error("invalid base64 tail"));
            }
            data.extend(&x.to_be_bytes()[1..4 - pad])
        }
        return Ok(data);
    }
    let mut bytes = vec![];
    let mut it = text.bytes();
    while let Some(c) = it.next() {
        bytes.push(if c == b'%' {
            let mut hex = || {
                it.next()
                    .and_then(|x| char::from(x).to_digit(16))
                    .ok_or_else(|| error("URI escape"))
            };
            (16 * hex()? + hex()?) as u8
        } else {
            c
        });
    }
    inputs.read(&relative(path, &String::from_utf8(bytes).map_err(error)?)?)
}
fn view<'a>(doc: &Value, buffers: &'a [Cow<'_, [u8]>], id: usize) -> Result<&'a [u8]> {
    let v = &doc["bufferViews"][id];
    if v.get("extensions").is_some() {
        return Err(unsupported(format!("bufferView {id} extensions")));
    }
    let b = buffers
        .get(field(v, "buffer")?)
        .ok_or_else(|| error(format!("bufferView {id} missing buffer")))?;
    slice(b, offset(v)?, field(v, "byteLength")?)
}
fn unit(kind: usize) -> Result<usize> {
    match kind {
        5120 | 5121 => Ok(1),
        5122 | 5123 => Ok(2),
        5125 | 5126 => Ok(4),
        _ => Err(error(format!("componentType {kind}"))),
    }
}
fn sparse<'a>(
    doc: &Value,
    b: &'a [Cow<'_, [u8]>],
    s: &Value,
    size: usize,
    count: usize,
) -> Result<impl Iterator<Item = (usize, &'a [u8])> + use<'a>> {
    let n = field(s, "count")?;
    let idx = &s["indices"];
    let k = field(idx, "componentType")?;
    if !matches!(k, 5121 | 5123 | 5125) || n == 0 || n > count {
        return Err(error("invalid sparse layout"));
    }
    let len = unit(k)?;
    let source = |item: &Value, width: usize| -> Result<&'a [u8]> {
        let v = field(item, "bufferView")?;
        if doc["bufferViews"][v].get("byteStride").is_some() {
            return Err(error("strided sparse data"));
        }
        slice(view(doc, b, v)?, offset(item)?, n * width)
    };
    let ids = source(idx, len)?.chunks_exact(len).map(move |x| {
        let mut buf = [0; 4];
        buf[..len].copy_from_slice(x);
        u32::from_le_bytes(buf) as usize
    });
    let mut last = None;
    for i in ids.clone() {
        if i >= count || last.is_some_and(|j| j >= i) {
            return Err(error("unordered or out-of-range sparse index"));
        }
        last = Some(i)
    }
    Ok(ids.zip(source(&s["values"], size)?.chunks_exact(size)))
}
pub(super) fn attributes(doc: &Value) -> Result<BTreeSet<usize>> {
    let mut ids = BTreeSet::new();
    for mesh in list(doc, "meshes")? {
        for p in array(&mesh["primitives"])? {
            for attrs in std::iter::once(&p["attributes"]).chain(list(p, "targets")?) {
                for id in attrs
                    .as_object()
                    .ok_or_else(|| error("expected attributes"))?
                    .values()
                {
                    ids.insert(number(id, "attribute")?);
                }
            }
        }
    }
    Ok(ids)
}
fn repack(
    doc: &mut Value,
    buffers: &[Cow<'_, [u8]>],
    native: bool,
    precision: &mut Precision,
) -> Result<Vec<u8>> {
    let mut data = vec![];
    let mut views = vec![];
    let mut positions = BTreeSet::new();
    let mut times = BTreeSet::new();
    let mut values = BTreeSet::new();
    for m in list(doc, "meshes")? {
        for p in array(&m["primitives"])? {
            positions.insert(field(&p["attributes"], "POSITION")?);
        }
    }
    for a in list(doc, "animations")? {
        for s in array(&a["samplers"])? {
            times.insert(field(s, "input")?);
            values.insert(field(s, "output")?);
        }
    }
    let vertex = attributes(doc)?;
    let mut accessors = take_list(doc, "accessors")?;
    for (id, a) in accessors.iter_mut().enumerate() {
        let kind = field(a, "componentType")?;
        let mut local = Precision::default();
        let wide = kind == FIXED as usize;
        if native && wide || !native && kind == 5126 || a.get("extensions").is_some() {
            return Err(unsupported(format!("accessor {id} type or extensions")));
        }
        let width = if wide { 32 } else { unit(kind)? };
        let dim = match a["type"].as_str() {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            Some("MAT2") if width >= 2 => 4,
            Some("MAT3") if width >= 4 => 9,
            Some("MAT4") => 16,
            _ => return Err(unsupported(format!("accessor {id} shape or padded matrix"))),
        };
        let count = field(a, "count")?;
        let size = width * dim;
        let fixed = wide || kind == 5126;
        if count == 0
            || a.get("normalized")
                .is_some_and(|x| !x.is_boolean() || x == true && kind >= 5125)
        {
            return Err(error(format!("accessor {id} count or normalization")));
        }
        let out_size = if fixed {
            dim * if native { 32 } else { 4 }
        } else {
            size
        };
        let stride = if vertex.contains(&id) {
            out_size.next_multiple_of(4)
        } else {
            out_size
        };
        let start = data.len().next_multiple_of(4);
        if start + count * stride > u32::MAX as usize {
            return Err(error(format!("accessor {id} exceeds 32-bit container")));
        }
        let mut v = json!({"buffer":0,"byteOffset":start,"byteLength":stride*count});
        if stride != out_size {
            v["byteStride"] = json!(stride)
        }
        let source = if let Some(i) = a.get("bufferView") {
            let i = number(i, "bufferView")?;
            let old = &doc["bufferViews"][i];
            let step = old
                .get("byteStride")
                .map_or(Ok(size), |x| number(x, "byteStride"))?;
            if step < size
                || step % width != 0
                || step > (if native { 252 } else { 4096 })
                || native && (offset(old)? + offset(a)?) % width.min(4) != 0
            {
                return Err(error(format!("accessor {id} stride or alignment")));
            }
            for k in ["target", "name", "extras"] {
                if let Some(x) = old.get(k) {
                    v[k] = x.clone()
                }
            }
            Some((
                slice(
                    view(doc, buffers, i)?,
                    offset(a)?,
                    (count - 1) * step + size,
                )?,
                step,
            ))
        } else {
            None
        };
        if source.is_none() && a.get("sparse").is_none() {
            return Err(unsupported(format!("accessor {id} has no data")));
        }
        let mut changes = a
            .get("sparse")
            .map(|s| sparse(doc, buffers, s, size, count))
            .transpose()?
            .into_iter()
            .flatten()
            .peekable();
        data.reserve(start + count * stride - data.len());
        data.resize(start, 0);
        let zero = [0u8; 512];
        let bounded = fixed && (a.get("min").is_some() || a.get("max").is_some());
        let mut minima = [Q::MAX; 16];
        let mut maxima = [-Q::MAX; 16];
        for i in 0..count {
            let row = if changes.peek().is_some_and(|(j, _)| *j == i) {
                changes.next().unwrap().1
            } else if let Some((raw, step)) = source {
                &raw[i * step..i * step + size]
            } else {
                &zero[..size]
            };
            if fixed {
                for (j, c) in row.chunks_exact(width).enumerate() {
                    let x = if native {
                        decode(c).map_err(|e| {
                            error(format!("accessor {id} row {i}/{j}: {}", e.message))
                        })?
                    } else {
                        Q(I256::from_le_bytes(c.try_into().unwrap()))
                    };
                    if bounded {
                        minima[j] = minima[j].min(x);
                        maxima[j] = maxima[j].max(x);
                    }
                    if native {
                        data.extend(x.0.to_le_bytes())
                    } else {
                        data.extend(local.encode(x, id, i * dim + j)?)
                    }
                }
            } else {
                data.extend(row);
                data.resize(data.len() + stride - size, 0)
            }
        }
        // glTF bounds have the component type's precision, even if the
        // JSON writer chose a shorter decimal. MGB bounds are exact Q.
        if bounded {
            for (name, limit) in [("min", minima), ("max", maxima)] {
                if let Some(values) = a.get(name) {
                    let values: Vec<Q> = serde_json::from_value(values.clone()).map_err(error)?;
                    let mut out = Vec::with_capacity(dim);
                    if values.len() != dim {
                        return Err(error(format!("accessor {id} {name} length")));
                    }
                    for (j, value) in values.into_iter().enumerate() {
                        let declared = if native {
                            Q::decode_component(value.encode_component())
                        } else {
                            value
                        };
                        if declared != limit[j] {
                            return Err(error(format!(
                                "accessor {id} {name}[{j}] disagrees with payload"
                            )));
                        }
                        out.push(if native {
                            declared
                        } else {
                            Q::decode_component(declared.encode_component())
                        });
                    }
                    a[name] = json!(out);
                }
            }
        }
        if !native && fixed {
            precision.include(&local);
            if positions.contains(&id) {
                precision.position_max = precision.position_max.max(local.max)
            }
            if times.contains(&id) {
                precision.time_max = precision.time_max.max(local.max)
            }
            if values.contains(&id) {
                precision.animation_max = precision.animation_max.max(local.max)
            }
        }
        if fixed {
            a["componentType"] = json!(if native { FIXED } else { 5126 })
        }
        remove(a, "byteOffset");
        remove(a, "sparse");
        a["bufferView"] = json!(views.len());
        views.push(v);
    }
    let mut images = take_list(doc, "images")?;
    for (i, img) in images.iter_mut().enumerate() {
        let bytes = view(doc, buffers, field(img, "bufferView")?)?;
        let mime = mime(bytes)?;
        if img["mimeType"] != mime {
            return Err(error(format!("image {i} MIME mismatch")));
        }
        data.resize(data.len().next_multiple_of(4), 0);
        img["bufferView"] = json!(views.len());
        views.push(json!({"buffer":0,"byteOffset":data.len(),"byteLength":bytes.len()}));
        data.extend(bytes)
    }
    if doc.get("images").is_some() {
        doc["images"] = Value::Array(images)
    }
    doc["accessors"] = Value::Array(accessors);
    doc["bufferViews"] = Value::Array(views);
    doc["buffers"] = json!([{"byteLength":data.len()}]);
    Ok(data)
}
pub(super) fn mime(bytes: &[u8]) -> Result<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok("image/png")
    } else if bytes.starts_with(&[255, 216, 255]) {
        Ok("image/jpeg")
    } else if bytes.starts_with(b"\xABKTX 20\xBB\r\n\x1A\n") {
        Ok("image/ktx2")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Ok("image/webp")
    } else {
        Err(unsupported(
            "image encoding (expected PNG, JPEG, KTX2 or WebP)",
        ))
    }
}

fn extensions(doc: &Value) -> Result<()> {
    let mut used = BTreeSet::new();
    for name in list(doc, "extensionsUsed")? {
        let name = name.as_str().ok_or_else(|| error("extension name"))?;
        if !matches!(
            name,
            "KHR_materials_anisotropy"
                | "KHR_materials_clearcoat"
                | "KHR_materials_dispersion"
                | "KHR_materials_diffuse_transmission"
                | "KHR_materials_emissive_strength"
                | "KHR_materials_ior"
                | "KHR_materials_iridescence"
                | "KHR_materials_pbrSpecularGlossiness"
                | "KHR_materials_sheen"
                | "KHR_materials_specular"
                | "KHR_materials_transmission"
                | "KHR_materials_unlit"
                | "KHR_materials_variants"
                | "KHR_materials_volume"
                | "KHR_materials_volume_scatter"
                | "KHR_texture_transform"
                | "KHR_texture_basisu"
                | "EXT_texture_webp"
                | "KHR_lights_punctual"
                | "EXT_mesh_gpu_instancing"
                | "KHR_mesh_quantization"
        ) {
            return Err(unsupported(format!("cannot remap {name}")));
        }
        if !used.insert(name) {
            return Err(error(format!("duplicate extension {name}")));
        }
    }
    for x in list(doc, "extensionsRequired")? {
        if !x.as_str().is_some_and(|k| used.contains(k)) {
            return Err(unsupported(format!("undeclared required extension {x}")));
        }
    }
    // A producer may omit extensionsUsed. Never drop an unknown payload when
    // rewriting its parent (particularly compressed mesh and buffer views).
    fn visit(v: &Value, used: &BTreeSet<&str>) -> Result<()> {
        if let Some(map) = v.as_object() {
            for (k, x) in map {
                if k == "extras" {
                    continue;
                }
                if k == "extensions" {
                    for (name, payload) in x
                        .as_object()
                        .ok_or_else(|| error("expected extensions object"))?
                    {
                        if !used.contains(name.as_str()) {
                            return Err(unsupported(format!("undeclared extension {name}")));
                        }
                        if !payload.is_object() {
                            return Err(error(format!("invalid {name} payload")));
                        }
                    }
                }
                visit(x, used)?;
            }
        } else if let Some(items) = v.as_array() {
            for item in items {
                visit(item, used)?;
            }
        }
        Ok(())
    }
    visit(doc, &used)
}
pub(super) fn decode_images(src: &Source) -> Result<()> {
    let buffers = [Cow::Borrowed(src.payload())];
    for (id, img) in list(&src.doc, "images")?.iter().enumerate() {
        let bytes = view(&src.doc, &buffers, field(img, "bufferView")?)?;
        texture::decode_image(bytes).map_err(|mut e| {
            e.message = format!("embedded image {id}: {}", e.message);
            e
        })?;
    }
    Ok(())
}
pub(super) fn validate(src: &Source) -> Result<()> {
    let doc = &src.doc;
    if src.bin.end != src.bytes.len() {
        return Err(unsupported("additional MGB chunks"));
    }
    extensions(doc)?;
    let buffers = array(&doc["buffers"])?;
    if buffers.len() != 1 || buffers[0].get("uri").is_some() {
        return Err(unsupported("MGB requires one embedded buffer"));
    }
    for i in 0..list(doc, "accessors")?.len() {
        src.stream(i)?;
    }
    let payload = [Cow::Borrowed(src.payload())];
    for (i, img) in list(doc, "images")?.iter().enumerate() {
        if img.get("uri").is_some() {
            return Err(unsupported("external MGB image"));
        }
        let bytes = view(doc, &payload, field(img, "bufferView")?)?;
        if doc["asset"].get("textureContract").is_none() && img["mimeType"] != mime(bytes)? {
            return Err(error(format!("image {i} MIME mismatch")));
        }
    }
    let nodes = array(&doc["nodes"])?;
    let check = |v: &Value, k: &str| -> Result<usize> {
        let i = number(v, k)?;
        if doc[k].get(i).is_none() {
            return Err(error(format!("missing {k}[{i}]")));
        }
        Ok(i)
    };
    for scene in list(doc, "scenes")? {
        for n in list(scene, "nodes")? {
            check(n, "nodes")?;
        }
    }
    if let Some(s) = doc.get("scene") {
        check(s, "scenes")?;
    }
    let mut parent = vec![None; nodes.len()];
    for (id, n) in nodes.iter().enumerate() {
        if n.get("matrix").is_some()
            && ["rotation", "translation", "scale"]
                .iter()
                .any(|k| n.get(k).is_some())
        {
            return Err(error(format!("node {id}: matrix with TRS")));
        }
        if let Some(ext) = n["extensions"].get("EXT_mesh_gpu_instancing") {
            let attrs = ext["attributes"]
                .as_object()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| error("empty instance attributes"))?;
            let mut count = None;
            for (name, value) in attrs {
                let s = src.stream(check(value, "accessors")?)?;
                if count.replace(s.count).is_some_and(|n| n != s.count)
                    || match name.as_str() {
                        "TRANSLATION" | "SCALE" => s.components != 3,
                        "ROTATION" => s.components != 4,
                        k => !k.starts_with('_'),
                    }
                {
                    return Err(error(format!(
                        "node {id}: invalid instance attribute {name}"
                    )));
                }
            }
        }
        if let Some(ext) = n["extensions"].get("KHR_lights_punctual") {
            let light = field(ext, "light")?;
            if doc["extensions"]["KHR_lights_punctual"]["lights"]
                .get(light)
                .is_none()
            {
                return Err(error(format!("node {id}: missing light {light}")));
            }
        }
        let local = Source::local_transform(n)?;
        if !local.is_finite() {
            return Err(error(format!("invalid transform of node {id}")));
        }
        for child in list(n, "children")? {
            let j = check(child, "nodes")?;
            if parent[j].replace(id).is_some() {
                return Err(error(format!("multiple parents for node {j}")));
            }
        }
        for (key, k) in [("mesh", "meshes"), ("skin", "skins"), ("camera", "cameras")] {
            if let Some(v) = n.get(key) {
                check(v, k)?;
            }
        }
    }
    // Each node has at most one parent. Mark the current walk by its root
    // to detect cycles without repeatedly composing every ancestor matrix.
    let mut visited = vec![None; nodes.len()];
    for start in 0..nodes.len() {
        let mut current = Some(start);
        while let Some(id) = current {
            match visited[id] {
                Some(k) if k == start => return Err(error(format!("node cycle through {id}"))),
                Some(_) => break,
                None => {
                    visited[id] = Some(start);
                    current = parent[id]
                }
            }
        }
    }
    for (id, skin) in list(doc, "skins")?.iter().enumerate() {
        let joints = array(&skin["joints"])?;
        if joints.is_empty() {
            return Err(error("empty skin"));
        }
        let mut unique = BTreeSet::new();
        for j in joints {
            if !unique.insert(check(j, "nodes")?) {
                return Err(error(format!("skin {id}: duplicate joint {j}")));
            }
        }
        if let Some(s) = skin.get("skeleton") {
            check(s, "nodes")?;
        }
        if let Some(v) = skin.get("inverseBindMatrices") {
            let s = src.stream(check(v, "accessors")?)?;
            s.continuous(16)?;
            if s.count != joints.len() {
                return Err(error("inverse bind count differs from joints"));
            }
        }
    }
    for (id, m) in array(&doc["meshes"])?.iter().enumerate() {
        let primitives = array(&m["primitives"])?;
        let first = primitives
            .first()
            .ok_or_else(|| error(format!("empty mesh {id}")))?;
        let targets = list(first, "targets")?.len();
        if m.get("weights").is_some() && list(m, "weights")?.len() != targets {
            return Err(error(format!(
                "mesh {id}: default weight count differs from morph targets"
            )));
        }
        for p in primitives {
            if list(p, "targets")?.len() != targets {
                return Err(error(format!(
                    "mesh {id}: inconsistent morph target counts"
                )));
            }
            if p.get("mode")
                .is_some_and(|v| v.as_u64().is_none_or(|n| n > 6))
            {
                return Err(unsupported(format!("primitive mode {}", p["mode"])));
            }
            if let Some(i) = p.get("material") {
                check(i, "materials")?;
            }
            let pos = src.stream(field(&p["attributes"], "POSITION")?)?;
            if pos.components != 3 {
                return Err(error("POSITION requires VEC3"));
            }
            for a in std::iter::once(&p["attributes"]).chain(list(p, "targets")?) {
                for v in a
                    .as_object()
                    .ok_or_else(|| error("attribute map"))?
                    .values()
                {
                    if src.stream(check(v, "accessors")?)?.count != pos.count {
                        return Err(error("attribute count differs from POSITION"));
                    }
                }
            }
            let count = if let Some(v) = p.get("indices") {
                let s = src.stream(check(v, "accessors")?)?;
                if s.components != 1 || s.normalized || !matches!(s.kind, 5121 | 5123 | 5125) {
                    return Err(error("invalid index type"));
                }
                for i in 0..s.count {
                    let mut n = [0; 4];
                    n[..s.size].copy_from_slice(s.row(i));
                    if u32::from_le_bytes(n) as usize >= pos.count {
                        return Err(error(format!(
                            "accessor {} index {i} outside POSITION",
                            s.id
                        )));
                    }
                }
                s.count
            } else {
                pos.count
            };
            if p.get("mode").is_none_or(|v| v == 4) && count % 3 != 0 {
                return Err(error("incomplete TRIANGLES primitive"));
            }
        }
    }
    for (id, n) in nodes.iter().enumerate() {
        if let Some(weights) = n.get("weights") {
            let m = &doc["meshes"][field(n, "mesh")?];
            if array(weights)?.len() != list(&m["primitives"][0], "targets")?.len() {
                return Err(error(format!(
                    "node {id}: weight count differs from morph targets"
                )));
            }
        }
    }
    for anim in list(doc, "animations")? {
        let samplers = array(&anim["samplers"])?;
        for s in samplers {
            let t = src.stream(check(&s["input"], "accessors")?)?;
            t.continuous(1)?;
            let mut prev = -ONE;
            for i in 0..t.count {
                let x = t.values(t.row(i))?[0];
                if x < ZERO || x <= prev {
                    return Err(error(format!("animation time accessor {} at {i}", t.id)));
                }
                prev = x;
            }
            check(&s["output"], "accessors")?;
        }
        let mut channels = BTreeSet::new();
        for c in array(&anim["channels"])? {
            let id = check(&c["target"]["node"], "nodes")?;
            let path = c["target"]["path"]
                .as_str()
                .ok_or_else(|| error("animation target.path"))?;
            if !channels.insert((id, path)) {
                return Err(error(format!("duplicate animation target {id}/{path}")));
            }
            let s = samplers
                .get(field(c, "sampler")?)
                .ok_or_else(|| error("animation sampler index"))?;
            let t = src.stream(field(s, "input")?)?;
            let y = src.stream(field(s, "output")?)?;
            let factor = match s.get("interpolation").map_or(Some("LINEAR"), Value::as_str) {
                Some("LINEAR" | "STEP") => 1,
                Some("CUBICSPLINE") => 3,
                _ => return Err(unsupported("animation interpolation")),
            };
            let (width, rows) = match path {
                "rotation" => (4, 1),
                "translation" | "scale" => (3, 1),
                "weights" => (
                    1,
                    list(
                        &doc["meshes"][field(&nodes[id], "mesh")?]["primitives"][0],
                        "targets",
                    )?
                    .len(),
                ),
                _ => return Err(unsupported(format!("animation path {path}"))),
            };
            if y.components != width
                || y.count != factor * rows * t.count
                || path != "weights" && nodes[id].get("matrix").is_some()
            {
                return Err(error(format!(
                    "invalid animation output for node {id}/{path}"
                )));
            }
        }
    }
    for (i, sampler) in list(doc, "samplers")?.iter().enumerate() {
        for (key, allowed) in [
            ("wrapS", &[33071, 33648, 10497][..]),
            ("wrapT", &[33071, 33648, 10497]),
            ("magFilter", &[9728, 9729]),
            ("minFilter", &[9728, 9729, 9984, 9985, 9986, 9987]),
        ] {
            if let Some(v) = sampler.get(key)
                && !allowed.contains(&number(v, key)?)
            {
                return Err(error(format!("sampler {i}: invalid {key} {v}")));
            }
        }
    }
    let binding = |info: &Value| -> Result<()> {
        check(&info["index"], "textures")?;
        if let Some(v) = info.get("texCoord") {
            number(v, "texCoord")?;
        }
        if let Some(transform) = info["extensions"].get("KHR_texture_transform") {
            for key in ["offset", "scale"] {
                if let Some(v) = transform.get(key) {
                    serde_json::from_value::<V2>(v.clone()).map_err(error)?;
                }
            }
            if let Some(v) = transform.get("rotation") {
                serde_json::from_value::<Q>(v.clone()).map_err(error)?;
            }
            if let Some(v) = transform.get("texCoord") {
                number(v, "texCoord")?;
            }
        }
        Ok(())
    };
    for (i, m) in list(doc, "materials")?.iter().enumerate() {
        if m.get("alphaMode")
            .is_some_and(|v| !matches!(v.as_str(), Some("OPAQUE" | "MASK" | "BLEND")))
            || m.get("doubleSided").is_some_and(|v| !v.is_boolean())
        {
            return Err(error(format!(
                "material {i}: invalid alphaMode or doubleSided"
            )));
        }
        let p = &m["pbrMetallicRoughness"];
        if let Some(ext) = m["extensions"].as_object() {
            for payload in ext.values() {
                for (name, value) in payload
                    .as_object()
                    .ok_or_else(|| error("material extension object"))?
                {
                    if name.ends_with("Texture") {
                        binding(value)?;
                    }
                }
            }
        }
        for info in [
            &m["normalTexture"],
            &m["occlusionTexture"],
            &m["emissiveTexture"],
            &p["baseColorTexture"],
            &p["metallicRoughnessTexture"],
        ] {
            if !info.is_null() {
                binding(info)?;
            }
        }
    }
    for t in list(doc, "textures")? {
        if t.get("source").is_none()
            && t["extensions"].get("KHR_texture_basisu").is_none()
            && t["extensions"].get("EXT_texture_webp").is_none()
        {
            return Err(error("texture has no supported image source"));
        }
        for (key, mime) in [
            ("KHR_texture_basisu", "image/ktx2"),
            ("EXT_texture_webp", "image/webp"),
        ] {
            if let Some(ext) = t["extensions"].get(key) {
                let id = check(&ext["source"], "images")?;
                if doc["images"][id]["mimeType"] != mime {
                    return Err(error(format!("{key} requires {mime} at image {id}")));
                }
            }
        }
        if let Some(s) = t.get("source") {
            check(s, "images")?;
        }
        if let Some(s) = t.get("sampler") {
            check(s, "samplers")?;
        }
    }
    Ok(())
}
pub(super) fn import(path: &Path, bytes: &[u8], inputs: &mut Inputs) -> Result<Vec<u8>> {
    Ok(import_source(path, bytes, inputs)?.bytes)
}

pub(super) fn import_source(path: &Path, bytes: &[u8], inputs: &mut Inputs) -> Result<Source> {
    decode_scene(path, bytes, Some(inputs))
}

pub(super) fn embedded_glb(path: &Path, bytes: &[u8]) -> Result<Source> {
    decode_scene(path, bytes, None)
}

fn decode_scene(path: &Path, bytes: &[u8], mut inputs: Option<&mut Inputs>) -> Result<Source> {
    let (mut doc, mut bin) = if ext(path)? == "glb" {
        if !bytes.starts_with(b"glTF")
            || word(bytes, 4)? != 2
            || word(bytes, 8)? != bytes.len()
            || word(bytes, 16)? != 0x4e4f534a
        {
            return Err(error("invalid GLB 2.0 header"));
        }
        let n = word(bytes, 12)?;
        if n % 4 != 0 {
            return Err(error("unaligned JSON"));
        }
        let end = 20 + n;
        let data = if end == bytes.len() {
            None
        } else {
            let len = word(bytes, end)?;
            if word(bytes, end + 4)? != 0x004e4942 || end + 8 + len != bytes.len() || len % 4 != 0 {
                return Err(unsupported("invalid BIN length or extra chunks"));
            }
            Some(&bytes[end + 8..])
        };
        (strict_json(slice(bytes, 20, n)?)?, data)
    } else {
        (strict_json(bytes)?, None)
    };
    if doc["asset"]["version"] != "2.0"
        || doc["asset"].get("format").is_some()
        || doc["asset"].get("textureContract").is_some()
    {
        return Err(error("expected standard glTF 2.0 asset"));
    }
    if doc["asset"].get("minVersion").is_some_and(|v| v != "2.0") {
        return Err(unsupported("requires a different glTF version"));
    }
    extensions(&doc)?;
    let mut buffers = vec![];
    for (id, b) in array(&doc["buffers"])?.iter().enumerate() {
        let n = field(b, "byteLength")?;
        let data = if let Some(u) = b.get("uri") {
            Cow::Owned(uri(
                path,
                u,
                inputs
                    .as_deref_mut()
                    .ok_or_else(|| unsupported("target requires embedded GLB buffer"))?,
            )?)
        } else if id == 0 {
            Cow::Borrowed(bin.take().ok_or_else(|| error("missing BIN"))?)
        } else {
            return Err(error("missing buffer URI"));
        };
        if data.len() < n || data.len() > n + if b.get("uri").is_some() { 0 } else { 3 } {
            return Err(error(format!("buffer {id} length mismatch")));
        }
        buffers.push(match data {
            Cow::Owned(mut d) => {
                d.truncate(n);
                Cow::Owned(d)
            }
            Cow::Borrowed(d) => Cow::Borrowed(&d[..n]),
        })
    }
    if bin.is_some() {
        return Err(error("unused BIN"));
    }
    for id in 0..list(&doc, "bufferViews")?.len() {
        view(&doc, &buffers, id)?;
    }
    for i in 0..list(&doc, "images")?.len() {
        if let Some(u) = doc["images"][i].get("uri") {
            let data = uri(
                path,
                u,
                inputs
                    .as_deref_mut()
                    .ok_or_else(|| unsupported("target requires embedded GLB images"))?,
            )?;
            let mime = mime(&data)?;
            if let Some(declared) = u
                .as_str()
                .and_then(|s| s.strip_prefix("data:"))
                .and_then(|s| s.split_once(';'))
                .map(|(ty, _)| ty)
                && !declared.is_empty()
                && declared != "application/octet-stream"
                && declared != mime
            {
                return Err(error(format!("image {i} URI MIME mismatch")));
            }
            let idx = push_array(
                &mut doc,
                "bufferViews",
                json!({"buffer":buffers.len(),"byteLength":data.len()}),
            );
            buffers.push(Cow::Owned(data));
            let img = &mut doc["images"][i];
            if img.get("bufferView").is_some() || img.get("mimeType").is_some_and(|x| x != mime) {
                return Err(error("ambiguous image source or invalid MIME"));
            }
            remove(img, "uri");
            img["bufferView"] = json!(idx);
            img["mimeType"] = json!(mime);
        }
    }
    let data = repack(&mut doc, &buffers, true, &mut Precision::default())?;
    let src = Source::decode(container(doc, data, true)?)?;
    validate(&src)?;
    Ok(src)
}
pub(super) fn attributes_report(doc: &Value, output: &str, pkg: &mut Package) -> Result<()> {
    let scene = matches!(output, "mgb" | "gltf" | "glb");
    let mut preserved = BTreeSet::new();
    let mut lost = BTreeSet::new();
    for mesh in list(doc, "meshes")? {
        for p in array(&mesh["primitives"])? {
            for key in p["attributes"]
                .as_object()
                .ok_or_else(|| error("attribute map"))?
                .keys()
            {
                if scene
                    || key == "POSITION"
                    || output != "stl"
                        && matches!(key.as_str(), "NORMAL" | "TEXCOORD_0" | "COLOR_0")
                {
                    preserved.insert(key.as_str());
                } else {
                    lost.insert(key.as_str());
                }
            }
            if !list(p, "targets")?.is_empty() {
                if scene {
                    preserved.insert("morph_targets");
                } else {
                    lost.insert("morph_targets");
                }
            }
        }
    }
    for key in [
        "scenes",
        "nodes",
        "skins",
        "animations",
        "cameras",
        "materials",
        "textures",
        "images",
    ] {
        if !list(doc, key)?.is_empty() {
            if scene {
                preserved.insert(key);
            } else {
                lost.insert(key);
            }
        }
    }
    let linear = doc["asset"].get("textureContract").is_some();
    pkg.report["attributes"] = json!({"preserved":preserved,"lost_or_reconstructed":lost});
    pkg.report["node_changes"] = json!(if scene {
        "preserved"
    } else {
        "base_pose_world_flattened"
    });
    pkg.report["material_changes"] = json!(match output {
        "obj" => "mtl_subset",
        "ply" | "stl" => "not_representable",
        "glb" | "gltf" if linear => "linear_master_to_png16",
        _ => "preserved",
    });
    pkg.report["units"] =
        json!({"scale":1,"output":if scene{"metres"}else{"unitless_assumed_metres"}});
    pkg.report["coordinate_system"] = json!({"axis_conversion":"none","world_transforms_baked":!scene,
        "mirrored_winding_corrected_when_baked":!scene});
    if matches!(output, "mgb" | "obj" | "ply") {
        pkg.report["precision"] =
            json!({"domain":if output=="mgb"{"Q127.128"}else{"Q127.128 -> decimal text"}});
    }
    Ok(())
}
pub(super) fn export(src: Source, path: &Path, pkg: Package) -> Result<Package> {
    export_buffers(src.doc, vec![Cow::Borrowed(&src.bytes[src.bin])], path, pkg)
}

pub(super) fn export_buffers(
    mut doc: Value,
    mut buffers: Vec<Cow<'_, [u8]>>,
    path: &Path,
    mut pkg: Package,
) -> Result<Package> {
    let linear = doc["asset"].get("textureContract").is_some();
    remove(&mut doc["asset"], "format");
    let mut stats = Precision::default();
    if linear {
        let mut images = take_list(&mut doc, "images")?;
        let mut errors = vec![];
        for img in &mut images {
            let bytes = view(&doc, &buffers, field(img, "bufferView")?)?;
            let role = img["semantic"]
                .as_str()
                .ok_or_else(|| error("missing linear map semantic"))?;
            let color = matches!(role, "base_color" | "emissive");
            let mut image = Image::decode(bytes)?;
            let worst = texture::quantize(&mut image, Sample::Unorm16).map_err(|e| {
                unsupported(format!(
                    "{role} cannot be stored as UNORM16 without clipping: {}",
                    e.message
                ))
            })?;
            if color {
                texture::gamma(&mut image, false)?
            }
            let data = image.encode(if color { "srgb" } else { "data" })?;
            errors.push(json!({"semantic":role,"max_linear_quantization_q32":worst,"srgb":color}));
            let idx = push_array(
                &mut doc,
                "bufferViews",
                json!({"buffer":buffers.len(),"byteLength":data.len()}),
            );
            buffers.push(Cow::Owned(data));
            img["bufferView"] = json!(idx);
            img["mimeType"] = json!("image/png");
            for k in ["storage", "semantic", "atlas"] {
                remove(img, k)
            }
        }
        doc["images"] = Value::Array(images);
        remove(&mut doc["asset"], "textureContract");
        pkg.report["linear_images"] = json!(errors);
        pkg.loss("linear_maps", "linear master contract replaced by PNG16; color transfer rounded, auxiliary maps unbound")
    }
    let data = repack(&mut doc, &buffers, false, &mut stats)?;
    pkg.report["precision"] = stats.report();
    pkg.report["precision"]["max_local_position_m"] = json!(stats.position_max);
    pkg.report["precision"]["max_animation_time_s"] = json!(stats.time_max);
    pkg.report["precision"]["max_animation_output_component"] = json!(stats.animation_max);
    if stats.changed != 0 {
        pkg.loss("binary32", "binary32 rounding; see precision")
    }
    let output = if ext(path)? == "glb" {
        container(doc, data, false)?
    } else {
        let bin = path.with_extension("bin");
        let name = bin
            .file_name()
            .unwrap()
            .to_str()
            .ok_or_else(|| error("invalid filename"))?;
        let encoded: String = name
            .bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                    char::from(b).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect();
        doc["buffers"][0]["uri"] = json!(encoded);
        pkg.files.push((bin, data));
        serde_json::to_vec_pretty(&doc).map_err(error)?
    };
    Ok(pkg.finish(path, output))
}
