//! Static projection certification is distinct from permission to edit.
use super::*;

pub(super) fn blockers(rev: &Revision, posed: bool) -> Vec<String> {
    let mut blockers = vec![];
    match &rev.view.camera {
        None => blockers.push("camera: missing lens and scale".into()),
        Some(c) if !c.calibrated => {
            blockers.push("camera.calibrated: unknown physical scale".into())
        }
        _ => {}
    }
    if rev.view.image.is_none() {
        blockers.push("reference: missing original image".into());
    }
    if let Some(src) = rev.source.as_ref() {
        let d = &src.doc;
        for k in [
            "skins",
            "animations",
            "extensionsUsed",
            "extensionsRequired",
            "extensions",
        ] {
            if d.get(k).is_some() && !(posed && matches!(k, "skins" | "animations")) {
                blockers.push(format!(
                    "/{k}: static base pose without extensions required"
                ));
            }
        }
        if d["scenes"].as_array().is_none_or(|s| s.len() != 1)
            || d["buffers"].as_array().is_none_or(|s| s.len() != 1)
            || !d["buffers"][0]["uri"].is_null()
        {
            blockers.push("one scene and one embedded buffer required".into());
        }
        for (i, m) in d["materials"].as_array().into_iter().flatten().enumerate() {
            if m.get("alphaMode").is_some_and(|a| a != "OPAQUE") || m.get("extensions").is_some() {
                blockers.push(format!(
                    "/materials/{i}: transparent layers or material extensions"
                ));
            }
        }
        for (i, node) in d["nodes"].as_array().into_iter().flatten().enumerate() {
            for k in ["skin", "weights", "extensions"] {
                if node.get(k).is_some() && !(posed && matches!(k, "skin" | "weights")) {
                    blockers.push(format!("/nodes/{i}/{k}: no posed proof"));
                }
            }
        }
        for (i, m) in d["meshes"].as_array().into_iter().flatten().enumerate() {
            for (j, p) in m["primitives"].as_array().into_iter().flatten().enumerate() {
                for k in ["targets", "extensions"] {
                    if p.get(k).is_some() && !(posed && k == "targets") {
                        blockers.push(format!(
                            "/meshes/{i}/primitives/{j}/{k}: morph or extension"
                        ));
                    }
                }
            }
        }
        for (i, img) in d["images"].as_array().into_iter().flatten().enumerate() {
            if img.get("uri").is_some()
                || !img["bufferView"].is_u64()
                || img["mimeType"] != "image/png"
            {
                blockers.push(format!("/images/{i}: require embedded PNG bufferView"));
            }
        }
    } else {
        blockers.push("scene: no geometry".into());
    }
    blockers
}

pub(super) fn preflight(rev: &Revision) -> Value {
    let posed = rev.view.frozen.as_ref().is_some_and(|t| t.pose.is_some());
    json!({"blockers":blockers(rev,posed),"scope":if posed{"single declared pose"}else{"static opaque geometric projection"},"quality_status":"not_checked","verified":false,
        "model_to_image":if rev.view.evidence.is_some(){"not_checked"}else{"unverified"},
        "visibility":"requires continuous full-scene test; ambiguous layers inconclusive",
        "reference_orientation":"upright input required","distortion":"undistorted input required"})
}
impl glb::Source {
    // Freeze texture and material identity separately from changing POSITION
    // accessors. Reconstruct from the delivered BIN when reopening a model.
    pub(super) fn appearance(&self, keys: &[Key]) -> Result<Value> {
        let d = &self.doc;
        if d.get("images").is_none() && d.get("textures").is_none() {
            return Ok(Value::Null);
        }
        let fail = |s: &str| Error::new("precision_unverified", s);
        let images = d["images"]
            .as_array()
            .ok_or_else(|| fail("expected images array"))?;
        let mut payloads = vec![];
        for img in images {
            let id = img["bufferView"]
                .as_u64()
                .ok_or_else(|| fail("missing embedded image view"))? as usize;
            let view = &d["bufferViews"][id];
            let offset = view
                .get("byteOffset")
                .map_or(Some(0), Value::as_u64)
                .ok_or_else(|| fail("invalid PNG offset"))?;
            let len = view["byteLength"]
                .as_u64()
                .ok_or_else(|| fail("missing PNG length"))?;
            let end = offset
                .checked_add(len)
                .ok_or_else(|| fail("PNG view overflow"))?;
            if view["buffer"] != 0
                || end
                    > d["buffers"][0]["byteLength"]
                        .as_u64()
                        .ok_or_else(|| fail("missing buffer length"))?
                || view.get("extensions").is_some()
            {
                return Err(fail("invalid embedded PNG bounds or extension"));
            }
            let bytes = self
                .payload()
                .get(offset as usize..end as usize)
                .ok_or_else(|| fail("PNG outside BIN"))?;
            let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .map_err(bad)?;
            if reader.info().width as u64 * reader.info().height as u64 > 16_777_216 {
                return Err(fail("PNG exceeds 16 megapixels"));
            }
            let mut data = vec![
                0;
                reader
                    .output_buffer_size()
                    .ok_or_else(|| fail("PNG too large"))?
            ];
            reader.next_frame(&mut data).map_err(bad)?;
            payloads.push(json!({"view":view,"hash":artifact::hash(bytes)}));
        }
        let textures = d["textures"]
            .as_array()
            .ok_or_else(|| fail("missing textures"))?;
        for t in textures {
            if t["source"]
                .as_u64()
                .is_none_or(|i| i as usize >= images.len())
            {
                return Err(fail("invalid texture source"));
            }
        }
        let mut assignments = vec![];
        let mut assigned = false;
        for key in keys {
            let mesh = d["nodes"][key.node]["mesh"]
                .as_u64()
                .ok_or_else(|| fail("missing mesh"))? as usize;
            let prim = &d["meshes"][mesh]["primitives"][key.primitive];
            let mut uv = BTreeMap::new();
            for (name, value) in prim["attributes"]
                .as_object()
                .ok_or_else(|| fail("missing attributes"))?
            {
                if name.starts_with("TEXCOORD_") {
                    let a = value.as_u64().ok_or_else(|| fail("invalid UV accessor"))? as usize;
                    let n = prim["attributes"]["POSITION"]
                        .as_u64()
                        .ok_or_else(|| fail("missing POSITION"))?
                        as usize;
                    if d["accessors"][n]["count"] != d["accessors"][a]["count"] {
                        return Err(fail("UV and POSITION vertex counts differ"));
                    }
                    uv.insert(name, self.uv_identity(a)?);
                }
            }
            if let Some(slot) = prim.get("material") {
                let mat = &d["materials"][slot
                    .as_u64()
                    .ok_or_else(|| fail("invalid material index"))?
                    as usize];
                if mat.is_null() {
                    return Err(fail("missing assigned material"));
                }
                for ptr in [
                    "/pbrMetallicRoughness/baseColorTexture",
                    "/pbrMetallicRoughness/metallicRoughnessTexture",
                    "/normalTexture",
                    "/occlusionTexture",
                    "/emissiveTexture",
                ] {
                    if let Some(t) = mat.pointer(ptr) {
                        assigned = true;
                        let set = t
                            .get("texCoord")
                            .map_or(Some(0), Value::as_u64)
                            .ok_or_else(|| fail("invalid texCoord"))?;
                        if !uv.contains_key(&format!("TEXCOORD_{set}"))
                            || t["index"]
                                .as_u64()
                                .is_none_or(|i| i as usize >= textures.len())
                        {
                            return Err(fail("texture or required UV set missing"));
                        }
                    }
                }
            }
            assignments.push(json!({"key":key,"material":prim["material"],"uv":uv}));
        }
        Ok(
            json!({"assigned":assigned,"images":images,"payloads":payloads,"textures":textures,"samplers":d["samplers"],"materials":d["materials"],"assignments":assignments}),
        )
    }
}
