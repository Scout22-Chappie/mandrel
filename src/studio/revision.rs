use super::*;
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum NodeEdit {
    Copy {
        name: String,
        delta_mm: V3,
    },
    Instantiate {
        name: String,
        parent: Option<usize>,
        translation_mm: V3,
        rotation_xyzw: Option<Box<V4>>,
        scale: Option<V3>,
    },
    Delete,
    Rename {
        name: String,
    },
    Reparent {
        parent: Option<usize>,
    },
    Isolate,
    ApplyShared,
}
fn children<'a>(n: &'a mut Value, field: &str) -> Result<&'a mut Vec<Value>> {
    n.as_object_mut()
        .ok_or_else(|| bad("missing node or scene"))?
        .entry(field)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| bad("invalid node list"))
}
fn set_matrix(n: &mut Value, mut m: Affine) -> Result<()> {
    let a = m.basis.0[0].normalize();
    let b = m.basis.0[1].normalize();
    let c = m.basis.0[2].normalize();
    if !m.inverse().is_finite()
        || a.dot(b).abs().max(a.dot(c).abs()).max(b.dot(c).abs()) > (num(1) / num(1000000u128))
    {
        return Err(bad(
            "reparent would introduce shear or singular local frame",
        ));
    }
    for k in ["scale", "translation", "rotation"] {
        n.as_object_mut().unwrap().remove(k);
    }
    m.origin /= num(1000);
    n["matrix"] = json!(m.to_cols_array());
    Ok(())
}
fn material(rev: &Revision, key: Key) -> Result<Option<(&Value, Option<usize>)>> {
    let src = rev.src()?;
    if let Some(p) = &rev.native {
        let id = &src.doc["nodes"][key.node]["name"];
        if let Some(slot) = p.doc["parts"].as_array().and_then(|parts| {
            parts
                .iter()
                .find(|part| part["part_id"] == *id)?
                .get("material")
        }) {
            let definition = p.doc["materials"]
                .as_array()
                .and_then(|list| list.iter().find(|m| m["id"] == *slot))
                .unwrap_or(slot);
            return Ok(Some((definition, None)));
        }
    }
    let (_, primitive) = src.binding(key)?;
    let slot = rev
        .changes
        .get(&key)
        .and_then(|p| p.material)
        .or_else(|| primitive["material"].as_u64().map(|i| i as usize));
    Ok(slot.map(|i| (&src.doc["materials"][i], Some(i))))
}

fn attributes_changed(
    a: &Revision,
    b: &Revision,
    key: Key,
    x: &Geometry,
    y: &Geometry,
) -> Result<bool> {
    let (left, right) = (a.src()?, b.src()?);
    let (pa, pb) = (a.changes.get(&key), b.changes.get(&key));
    if std::ptr::eq(left, right)
        && x.removed == y.removed
        && pa.is_none_or(|p| p.rows.is_empty() && p.topology.added.is_empty())
        && pb.is_none_or(|p| p.rows.is_empty() && p.topology.added.is_empty())
    {
        return Ok(false);
    }
    let added = pa.map_or(&[][..], |p| p.topology.added.as_slice());
    let other = pb.map_or(&[][..], |p| p.topology.added.as_slice());
    let streams = left.attributes(key, x.points.len() - added.len())?;
    let after = right.attributes(key, y.points.len() - other.len())?;
    if streams.keys().ne(after.keys())
        || left.doc["nodes"][key.node]["skin"] != right.doc["nodes"][key.node]["skin"]
    {
        return Ok(true);
    }
    for (path, s) in streams {
        if path == "/attributes/POSITION" {
            continue;
        }
        let t = &after[&path];
        if s.kind != t.kind
            || s.components != t.components
            || s.normalized != t.normalized
            || x.points.len() != y.points.len()
            || x.removed != y.removed
            || (0..x.points.len()).any(|i| {
                !x.removed.contains(&i)
                    && s.edited(i, &path, added, pa) != t.edited(i, &path, other, pb)
            })
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn same_lineage(a: &Revision, b: &Revision, key: Key) -> bool {
    fn sources(p: &Patch) -> impl Iterator<Item = [usize; 3]> + '_ {
        p.topology.added.iter().map(|v| v.source)
    }
    a.changes.get(&key).into_iter().flat_map(sources).eq(b
        .changes
        .get(&key)
        .into_iter()
        .flat_map(sources))
}

fn difference(iter: impl Iterator<Item = usize>, compact: bool) -> Option<Value> {
    if compact {
        let count = iter.count();
        (count != 0).then(|| json!(count))
    } else {
        let ids: Vec<_> = iter.map(Value::from).collect();
        (!ids.is_empty()).then_some(Value::Array(ids))
    }
}

impl Session {
    pub(super) fn node_edit(&mut self, id: usize, edit: NodeEdit) -> Result<Value> {
        let rev = &self.current;
        if rev.native.is_some() {
            return Err(bad("edit native part or template through native_edit"));
        }
        if rev.view.frozen.is_some() {
            return Err(Error::new("constraint_conflict", "frozen scene graph"));
        }
        let src = rev.src()?;
        blockout::graph_keys(src, false)?;
        let mut doc = src.doc.clone();
        let scene = doc["scene"].as_u64().unwrap_or(0) as usize;
        if doc["scenes"].as_array().unwrap().len() != 1 {
            return Err(bad("node edit requires one scene"));
        }
        let n = doc["nodes"].as_array().unwrap().len();
        let world = src.world(id)?;
        let dynamic = doc.get("animations").is_some()
            || doc.get("skins").is_some()
            || doc.get("extensionsUsed").is_some();
        let parent = doc["nodes"].as_array().unwrap().iter().position(|node| {
            node["children"]
                .as_array()
                .is_some_and(|a| a.contains(&json!(id)))
        });
        let mut target = id;
        let mut removed = false;
        let mut copies = BTreeMap::new();
        let detach = |doc: &mut Value| -> Result<()> {
            let ids = if let Some(p) = parent {
                children(&mut doc["nodes"][p], "children")?
            } else {
                children(&mut doc["scenes"][scene], "nodes")?
            };
            ids.retain(|i| i != id);
            if ids.is_empty()
                && let Some(p) = parent
            {
                doc["nodes"][p].as_object_mut().unwrap().remove("children");
            }
            Ok(())
        };
        match edit {
            NodeEdit::ApplyShared => {
                let mesh = doc["nodes"][id]["mesh"]
                    .as_u64()
                    .ok_or_else(|| bad("expected mesh instance"))?;
                let siblings = doc["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .enumerate()
                    .filter_map(|(i, n)| (n["mesh"] == mesh).then_some(i))
                    .collect::<Vec<_>>();
                if siblings.len() < 2
                    || rev.changes.is_empty()
                    || rev
                        .changes
                        .iter()
                        .any(|(k, p)| k.node != id || !p.topology.removed.is_empty())
                {
                    return Err(bad(
                        "apply_shared requires edits on exactly one shared instance without ID compaction",
                    ));
                }
                if !rev.view.constraints.is_empty()
                    || rev
                        .view
                        .bindings
                        .values()
                        .any(|b| siblings.contains(&b.key.node))
                    || rev.selections.values().chain(rev.region.iter()).any(|r| {
                        siblings.contains(&r.key.node)
                            && r.key.node != id
                            && (!r.thickness.is_empty() || r.selected != r.free)
                    })
                {
                    return Err(Error::new(
                        "constraint_conflict",
                        "shared instance is locked or bound",
                    ));
                }
                let packed = glb::Source::decode(src.encode(&rev.changes)?.0)?;
                let mut updated = packed.doc.clone();
                let edited = updated["nodes"][id]["mesh"].clone();
                if edited == mesh {
                    return Err(bad("no representable shared edit"));
                }
                for &i in &siblings {
                    updated["nodes"][i]["mesh"] = edited.clone()
                }
                let source = packed.with_doc(&updated)?;
                let result = json!({"node":id,"affected":siblings,"info":source.info()});
                let rev = self.revise();
                rev.changes.clear();
                rev.source = Some(Arc::new(source));
                rev.view.generated = false;
                return Ok(result);
            }
            NodeEdit::Rename { name } => {
                redline::id(&name)?;
                if rev.view.bindings.values().any(|b| b.key.node == id) {
                    return Err(Error::new(
                        "binding_invalid",
                        "rename requires unlocking linked curves",
                    ));
                }
                doc["nodes"][id]["name"] = json!(name)
            }
            NodeEdit::Isolate => {
                let k = doc["nodes"][id]["mesh"]
                    .as_u64()
                    .ok_or_else(|| bad("no mesh"))? as usize;
                let m = doc["meshes"][k].clone();
                let meshes = doc["meshes"].as_array_mut().unwrap();
                let idx = meshes.len();
                meshes.push(m);
                doc["nodes"][id]["mesh"] = json!(idx)
            }
            NodeEdit::Instantiate {
                name,
                parent,
                translation_mm,
                rotation_xyzw,
                scale,
            } => {
                redline::id(&name)?;
                if doc.get("animations").is_some() || doc.get("skins").is_some() {
                    return Err(bad("instantiate requires a static hierarchy"));
                }
                if parent.is_some_and(|p| p >= n) {
                    return Err(bad("missing instance parent"));
                }
                let q = rotation_xyzw.map_or(V4::new(ZERO, ZERO, ZERO, ONE), |q| *q);
                let norm = q.length_squared();
                if !norm.is_finite() || (norm - ONE).abs() > ONE / num(100000) {
                    return Err(bad("instantiate needs a unit XYZW quaternion"));
                }
                let local = Affine::from_scale_rotation_translation(
                    scale.unwrap_or(V3::splat(ONE)),
                    q,
                    translation_mm,
                )?;
                // Map every descendant before cloning. Node indices already
                // present, mesh/accessor IDs and local child transforms survive.
                let nodes = doc["nodes"].as_array_mut().unwrap();
                let mut order = vec![id];
                let mut k = 0;
                while k < order.len() {
                    let old = order[k];
                    copies.insert(old, n + k);
                    if let Some(children) = nodes[old]["children"].as_array() {
                        order.extend(children.iter().map(|v| v.as_u64().unwrap() as usize));
                    }
                    k += 1;
                }
                let mut names: BTreeSet<String> = nodes
                    .iter()
                    .flat_map(|node| {
                        [
                            &node["name"],
                            &node["extras"]["mandrel_id"],
                            &node["extras"]["part_id"],
                        ]
                    })
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect();
                for (i, old) in order.into_iter().enumerate() {
                    let mut instance = nodes[old].clone();
                    let key = if i == 0 {
                        name.clone()
                    } else {
                        format!("{name}.{i}")
                    };
                    if !names.insert(key.clone()) {
                        return Err(bad(format!("instance id already exists: {key}")));
                    }
                    if instance.get("extras").is_some_and(|v| !v.is_object()) {
                        return Err(bad("instantiate requires object-valued node extras"));
                    }
                    instance["extras"]["mandrel_id"] = json!(key);
                    instance["name"] = json!(key);
                    if let Some(children) =
                        instance.get_mut("children").and_then(Value::as_array_mut)
                    {
                        for child in children {
                            *child = json!(copies[&(child.as_u64().unwrap() as usize)]);
                        }
                    }
                    if i == 0 {
                        set_matrix(&mut instance, local)?;
                    }
                    nodes.push(instance);
                }
                target = n;
                if let Some(p) = parent {
                    children(&mut nodes[p], "children")?.push(json!(target));
                } else {
                    children(&mut doc["scenes"][scene], "nodes")?.push(json!(target));
                }
            }
            NodeEdit::Copy { name, delta_mm } => {
                redline::id(&name)?;
                if dynamic {
                    return Err(bad("copy requires static node"));
                }
                let mut node = doc["nodes"][id].clone();
                node.as_object_mut().unwrap().remove("children");
                node["name"] = json!(name);
                if node["extras"].is_object() {
                    node["extras"]["mandrel_id"] = json!(name);
                }
                set_matrix(&mut node, Affine::from_translation(delta_mm) * world)?;
                target = n;
                doc["nodes"].as_array_mut().unwrap().push(node);
                children(&mut doc["scenes"][scene], "nodes")?.push(json!(target));
                copies.insert(id, target);
            }
            NodeEdit::Delete => {
                if dynamic
                    || doc["nodes"][id].get("children").is_some()
                    || !rev.view.constraints.is_empty()
                    || rev.view.bindings.values().any(|b| b.key.node >= id)
                    || rev.changes.keys().any(|key| key.node >= id)
                {
                    return Err(bad(
                        "delete requires unbound static leaf without dependent edits",
                    ));
                }
                detach(&mut doc)?;
                doc["nodes"].as_array_mut().unwrap().remove(id);
                for node in doc["nodes"].as_array_mut().unwrap() {
                    if let Some(ids) = node.get_mut("children").and_then(Value::as_array_mut) {
                        for item in ids {
                            let i = item.as_u64().unwrap();
                            if i > id as u64 {
                                *item = json!(i - 1)
                            }
                        }
                    }
                }
                for item in children(&mut doc["scenes"][scene], "nodes")? {
                    let i = item.as_u64().unwrap();
                    if i > id as u64 {
                        *item = json!(i - 1)
                    }
                }
                removed = true;
            }
            NodeEdit::Reparent { parent: next } => {
                if dynamic || next == Some(id) || next == parent {
                    return Err(bad("reparent requires distinct static parent"));
                }
                let local = if let Some(i) = next {
                    src.world(i)?.inverse() * world
                } else {
                    world
                };
                detach(&mut doc)?;
                if let Some(i) = next {
                    children(&mut doc["nodes"][i], "children")?.push(json!(id))
                } else {
                    children(&mut doc["scenes"][scene], "nodes")?.push(json!(id))
                }
                set_matrix(&mut doc["nodes"][id], local)?;
            }
        }
        let new = src.with_doc(&doc)?;
        blockout::graph_keys(&new, false)?;
        let result = json!({"node":target,"deleted":removed,"copies":copies,"info":new.info(),"before_world":world,"after_world":if removed{Value::Null}else{json!(new.world(target)?)}});
        let rev = self.revise();
        rev.source = Some(Arc::new(new));
        rev.view.generated = false;
        if !copies.is_empty() {
            let copied: Vec<_> = rev
                .changes
                .iter()
                .filter(|(k, _)| copies.contains_key(&k.node))
                .map(|(k, p)| {
                    (
                        Key {
                            node: copies[&k.node],
                            primitive: k.primitive,
                        },
                        p.clone(),
                    )
                })
                .collect();
            rev.changes.extend(copied);
        }
        if removed {
            rev.region = None;
            rev.selections.clear();
        }
        Ok(result)
    }
    fn changed_keys(&self, name: &str, compact: bool) -> Result<Vec<Value>> {
        let old = self.marks.get(name).ok_or_else(|| bad("unknown version"))?;
        let now = &self.current;
        if Arc::ptr_eq(old, now) {
            return Ok(vec![]);
        }
        let mut changed = vec![];
        let same_source = matches!((&old.source,&now.source),(Some(a),Some(b)) if Arc::ptr_eq(a,b));
        let single = |rev: &Revision, key: Key, added: bool| -> Result<Value> {
            if !compact {
                return Ok(if added {
                    json!({"added":key})
                } else {
                    json!({"removed":key})
                });
            }
            let src = rev.src()?;
            let g = src.geometry(key, &rev.changes)?;
            let (_, p) = src.binding(key)?;
            let attributes = p["attributes"].as_object().is_some_and(|m| m.len() > 1)
                || p["targets"].as_array().is_some_and(|v| !v.is_empty());
            let mut row = json!({"key":key,"vertices":g.points.len()-g.removed.len(),"faces":g.faces.len(),"attributes_changed":attributes,"material_changed":material(rev,key)?.is_some(),"node_changed":true});
            row[if added { "added" } else { "removed" }] = json!(true);
            Ok(row)
        };
        let keys = if same_source {
            old.changes
                .keys()
                .chain(now.changes.keys())
                .copied()
                .collect::<BTreeSet<_>>()
        } else {
            let previous = old
                .source
                .as_deref()
                .map(asset::keys)
                .transpose()?
                .unwrap_or_default();
            let current = now
                .source
                .as_deref()
                .map(asset::keys)
                .transpose()?
                .unwrap_or_default();
            for &key in &previous {
                if current.binary_search(&key).is_err() {
                    changed.push(single(old, key, false)?);
                }
            }
            let mut common = BTreeSet::new();
            for key in current {
                if previous.binary_search(&key).is_ok() {
                    common.insert(key);
                } else {
                    changed.push(single(now, key, true)?);
                }
            }
            common
        };
        for key in keys {
            let (a, b) = (old.src()?, now.src()?);
            let x = a.geometry(key, &old.changes)?;
            let y = b.geometry(key, &now.changes)?;
            let vertices = difference(
                (0..x.points.len().max(y.points.len())).filter(|i| {
                    x.points.get(*i) != y.points.get(*i)
                        || x.removed.contains(i) != y.removed.contains(i)
                }),
                compact,
            );
            let faces = difference(
                (0..x.faces.len().max(y.faces.len()))
                    .filter(|i| x.faces.get(*i) != y.faces.get(*i)),
                compact,
            );
            let node_changed = !same_source
                && (a.doc["nodes"][key.node] != b.doc["nodes"][key.node]
                    || a.world(key.node)?.to_cols_array() != b.world(key.node)?.to_cols_array());
            let attributes_changed = attributes_changed(old, now, key, &x, &y)?;
            let material_changed = material(old, key)? != material(now, key)?;
            if vertices.is_some()
                || faces.is_some()
                || node_changed
                || attributes_changed
                || material_changed
            {
                let empty = || if compact { json!(0) } else { json!([]) };
                let mut row = json!({"key":key,"node_changed":node_changed,"attributes_changed":attributes_changed,"material_changed":material_changed});
                row["vertices"] = vertices.unwrap_or_else(empty);
                row["faces"] = faces.unwrap_or_else(empty);
                changed.push(row);
            }
        }
        Ok(changed)
    }
    pub(super) fn geometry_diff(&self, name: &str) -> Result<Vec<Value>> {
        self.changed_keys(name, false)
    }
    pub(super) fn revision_delta(&self, name: &str) -> Result<Value> {
        let mut result = json!({"name":name,"undo":self.history.len(),"redo":self.future.len()});
        result["delta"] = Value::Array(self.changed_keys(name, true)?);
        Ok(result)
    }
    pub(super) fn revision_diff(&self, name: &str) -> Result<Value> {
        let changed = self.geometry_diff(name)?;
        Ok(
            json!({"version":name,"geometry":changed,"before":self.marks[name].view,"after":self.current.view,"history":self.log,"undo":self.history.len(),"redo":self.future.len(),"versions":self.marks.keys().collect::<Vec<_>>()}),
        )
    }
    pub(super) fn restore_region(&mut self, name: &str) -> Result<Value> {
        let old = self
            .marks
            .get(name)
            .ok_or_else(|| bad("unknown checkpoint"))?;
        let r = self
            .current
            .region
            .as_ref()
            .ok_or_else(|| bad("select region"))?;
        let before = old.src()?.geometry(r.key, &old.changes)?;
        let active = self.current.src()?.geometry(r.key, &self.current.changes)?;
        let previous = old.src()?;
        let current = self.current.src()?;
        let unique_name = |s: &glb::Source| {
            let name = s.doc["nodes"][r.key.node]["name"].as_str()?;
            let mut matches = s.doc["nodes"]
                .as_array()?
                .iter()
                .filter(|n| n["name"] == name);
            matches.next()?;
            matches.next().is_none().then(|| name.to_owned())
        };
        let same_object = std::ptr::eq(previous, current)
            || unique_name(previous).is_some_and(|n| Some(n) == unique_name(current));
        if !same_object
            || !same_lineage(old, &self.current, r.key)
            || before.points.len() != active.points.len()
            || before.faces != active.faces
            || before.removed != active.removed
        {
            return Err(Error::new(
                "unresolved",
                "object or topology changed, select corresponding revision",
            ).details(json!({"status":"unresolved","key":r.key,"candidates":asset::keys(previous)?,"rebind":"checkout and select corresponding vertices"})));
        }
        let world = old.src()?.world(r.key.node)?;
        let values = r
            .free
            .iter()
            .map(|&i| (i, world.transform_point3(before.points[i])))
            .collect();
        self.step(Command::SetPositions { world_mm: values })
    }
    // Recompute from inputs and prior edits. Only pure operations are amendable.
    pub(super) fn amend(
        &mut self,
        index: usize,
        enabled: bool,
        replace: Option<Value>,
    ) -> Result<Value> {
        let mut log = self.log.clone();
        let mut disabled = BTreeSet::new();
        for i in 0..log.len() {
            if log[i]["op"] == "amend" {
                let idx = log[i]["index"].as_u64().unwrap() as usize;
                if log[i]["enabled"] == true {
                    disabled.remove(&idx);
                } else {
                    disabled.insert(idx);
                }
                if !log[i]["replace"].is_null() {
                    log[idx] = Arc::new(log[i]["replace"].clone())
                }
            }
        }
        let prior = log.get(index).ok_or_else(|| bad("unknown log index"))?;
        let name = prior["op"].as_str().unwrap();
        if !fillet::edits(name)
            && !matches!(
                prior["op"].as_str(),
                Some(
                    "move"
                        | "mesh_edit"
                        | "set_positions"
                        | "native_edit"
                        | "redline_edit"
                        | "blockout"
                        | "modify_region"
                        | "region"
                        | "adaptive_refine"
                        | "rebuild"
                )
            )
        {
            return Err(bad("not an amendable geometry operation"));
        }
        let tail = &log[index + 1..];
        if tail.iter().any(|c| {
            c["op"]
                .as_str()
                .is_some_and(|name| stack::OPS.contains(&name))
        }) {
            return Err(Error::new("unresolved", "amending a stack input would discard its saved bindings; restore the pre-stack revision first")
                .details(json!({"status":"unresolved","index":index,"candidates":self.marks.keys().collect::<Vec<_>>(),"rebind":"stack_edit or checkout a pre-stack version"})));
        }
        let check_topology = (fillet::topology(name)
            || matches!(
                prior["op"].as_str(),
                Some(
                    "mesh_edit"
                        | "adaptive_refine"
                        | "rebuild"
                        | "blockout"
                        | "native_edit"
                        | "redline_edit"
                )
            ))
            && tail.iter().any(|c| {
                c["op"].as_str().is_some_and(fillet::edits)
                    || matches!(
                        c["op"].as_str(),
                        Some(
                            "region"
                                | "modify_region"
                                | "mesh_edit"
                                | "adaptive_refine"
                                | "move"
                                | "set_positions"
                                | "rebuild"
                                | "retopology"
                                | "bind_curve"
                                | "node_edit"
                                | "path_bind"
                                | "constrain"
                        )
                    )
            });
        let previous = prior.clone();
        let was_enabled = !disabled.contains(&index);
        if let Some(c) = replace {
            if c["op"] != prior["op"] {
                return Err(bad("replace using the same operation"));
            }
            log[index] = Arc::new(c)
        }
        if enabled {
            disabled.remove(&index);
        } else {
            disabled.insert(index);
        }
        let mut trial = Session::default();
        let mut baseline = None;
        for (i, cmd) in log.iter().enumerate() {
            if cmd["op"] == "amend" {
                continue;
            }
            if check_topology && i == index {
                let mut original = trial.clone();
                if was_enabled {
                    original.dispatch(&previous, true)?;
                }
                baseline = Some(original);
            }
            if !disabled.contains(&i) {
                trial.dispatch(cmd, true).map_err(|e| {
                    Error::new("binding_invalid", format!("replay {i}: {}", e.message))
                })?;
            }
            if let Some(original) = &mut baseline {
                if i != index && !disabled.contains(&i) {
                    original.dispatch(cmd, true)?;
                }
                let old = &original.current;
                let new = &trial.current;
                let a = old
                    .source
                    .as_deref()
                    .map(asset::keys)
                    .transpose()?
                    .unwrap_or_default();
                let b = new
                    .source
                    .as_deref()
                    .map(asset::keys)
                    .transpose()?
                    .unwrap_or_default();
                let mut changed = a != b;
                if !changed {
                    for &key in &a {
                        let x = old.src()?.geometry(key, &old.changes)?;
                        let y = new.src()?.geometry(key, &new.changes)?;
                        if old.src()?.doc["nodes"][key.node]["name"]
                            != new.src()?.doc["nodes"][key.node]["name"]
                            || x.faces != y.faces
                            || x.points.len() != y.points.len()
                            || x.removed != y.removed
                            || !same_lineage(old, new, key)
                        {
                            changed = true;
                            break;
                        }
                    }
                }
                if changed {
                    return Err(Error::new("unresolved", "amend changes the topology of indexed downstream commands")
                        .details(json!({"status":"unresolved","index":i,"candidates":b,"rebind":"restore the producer, then select inputs explicitly with stack_add"})));
                }
            }
        }
        self.revise();
        self.current = trial.current;
        Ok(json!({"disabled":disabled,"index":index,"replayed":log.len()}))
    }
}
