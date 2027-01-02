//! Replayable Studio operations. A cached local result owns only one primitive's
//! changes on top of the last scene barrier, never another branch's live state.
use super::*;

pub(super) const OPS: &[&str] = &[
    "stack_add",
    "stack_edit",
    "stack_delete",
    "stack_duplicate",
    "stack_reorder",
    "stack_freeze",
    "stack_apply",
    "stack_query",
    "stack_compare",
    "stack_merge",
    "stack_restore",
];

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Op {
    #[serde(rename = "stack_add")]
    Add {
        id: String,
        command: Value,
        input: Option<Value>,
        #[serde(default)]
        depends_on: Vec<String>,
        #[serde(default)]
        links: Vec<Link>,
    },
    #[serde(rename = "stack_edit")]
    Edit {
        id: String,
        command: Option<Value>,
        input: Option<Value>,
        enabled: Option<bool>,
        depends_on: Option<Vec<String>>,
        links: Option<Vec<Link>>,
        #[serde(default)]
        rebind: bool,
    },
    #[serde(rename = "stack_delete")]
    Delete { id: String },
    #[serde(rename = "stack_duplicate")]
    Duplicate {
        id: String,
        new_id: String,
        input: Option<Value>,
    },
    #[serde(rename = "stack_reorder")]
    Reorder { order: Vec<String> },
    #[serde(rename = "stack_freeze")]
    Freeze { id: String, frozen: bool },
    #[serde(rename = "stack_apply")]
    Apply {},
    #[serde(rename = "stack_query")]
    Query {
        id: Option<String>,
        key: Option<Key>,
        offset: Option<usize>,
        limit: Option<usize>,
    },
    #[serde(rename = "stack_compare")]
    Compare { name: String },
    #[serde(rename = "stack_merge")]
    Merge { base: String, name: String },
    #[serde(rename = "stack_restore")]
    Restore { name: String },
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Link {
    from: String,
    pointer: String,
    target: String,
}

#[derive(Clone, PartialEq, Serialize)]
struct Spec {
    id: String,
    command: Value,
    input: Option<Value>,
    depends_on: Vec<String>,
    links: Vec<Link>,
    enabled: bool,
    frozen: bool,
}

impl Spec {
    fn op(&self) -> &str {
        self.command["op"].as_str().unwrap_or("")
    }

    fn dependencies(&self) -> impl Iterator<Item = &String> {
        self.depends_on
            .iter()
            .chain(self.links.iter().map(|l| &l.from))
    }

    // Keep selectors separate from commands. They are re-evaluated at the
    // appropriate point in the stack, not against the last active region.
    fn validate(&self) -> Result<Option<Key>> {
        redline::id(&self.id)?;
        let local = match self.op() {
            "move" | "set_positions" | "mesh_edit" | "rebuild" | "retopology"
            | "adaptive_refine" => true,
            name if fillet::edits(name) => {
                if self.command["preview_only"] == true
                    || self.command.get("visualization").is_some()
                {
                    return Err(bad("stack fillet edits must commit without visualization"));
                }
                true
            }
            "native_edit" | "node_edit" | "form" | "blockout" | "redline_edit" | "asset_edit"
            | "solve_constraints" | "heal_mesh" => false,
            _ => {
                return Err(bad(
                    "expected a supported side-effect-free modeling command",
                ));
            }
        };
        alignment::parse_command(&self.command)?;
        if self.depends_on.iter().collect::<BTreeSet<_>>().len() != self.depends_on.len() {
            return Err(bad("duplicate operation dependency"));
        }
        let mut targets = BTreeSet::new();
        for link in &self.links {
            if !targets.insert(&link.target)
                || !(link.pointer.starts_with("/command/") || link.pointer.starts_with("/result/"))
                || !self
                    .command
                    .pointer(&link.target)
                    .is_some_and(Value::is_number)
                || !(link.target.starts_with("/motion/")
                    && link.target != "/motion/towards"
                    && !link.target.contains("/target/")
                    || link.target.starts_with("/set/")
                    || link.target.starts_with("/changes/")
                        && link.target.split('/').nth(3) == Some("value")
                    || matches!(
                        link.target.as_str(),
                        "/thickness_mm"
                            | "/center_mm"
                            | "/radius_mm"
                            | "/t"
                            | "/action/t"
                            | "/action/factor"
                            | "/action/distance_mm"
                            | "/action/width_mm"
                            | "/action/depth_mm"
                            | "/action/radius_mm"
                            | "/action/strength_mm"
                    )
                    || link.target.starts_with("/action/delta_mm/"))
            {
                return Err(bad(
                    "link needs a unique existing numeric parameter target and a /command or /result pointer",
                ));
            }
        }
        match (&self.input, local) {
            (None, false) if matches!(self.op(), "asset_edit" | "heal_mesh") => {
                serde_json::from_value(self.command["key"].clone())
                    .map(Some)
                    .map_err(bad)
            }
            (None, false) => Ok(None),
            (Some(input), true) => {
                let key = match input["op"].as_str() {
                    Some("region") => &input["key"],
                    Some("selector_apply") if input.get("save_as").is_none() => &input["key"],
                    Some("modify_region") => {
                        let s = &input["spec"];
                        if s["operation"].as_str().is_some_and(|x| x != "replace")
                            || matches!(s["mode"].as_str(), Some("grow" | "shrink" | "invert"))
                            || (s.get("name").is_some()
                                && !matches!(s["mode"].as_str(), Some("named" | "binding")))
                        {
                            return Err(bad(
                                "stack input must select independently and may not rewrite a named selection",
                            ));
                        }
                        &s["key"]
                    }
                    _ => {
                        return Err(bad(
                            "expected region, modify_region or selector_apply (explicit key, no save_as) input",
                        ));
                    }
                };
                alignment::parse_command(input)?;
                if fillet::edits(self.op()) && self.command.get("key").is_some_and(|k| k != key) {
                    return Err(bad("fillet command key differs from stack input"));
                }
                serde_json::from_value(key.clone()).map(Some).map_err(bad)
            }
            _ => Err(bad("provide input only and always for regional operations")),
        }
    }

    fn indexed(&self) -> bool {
        fn raw_selector(v: &Value) -> bool {
            match v {
                Value::Object(m) => {
                    matches!(
                        v["kind"].as_str(),
                        Some("vertices" | "faces" | "edges" | "loop" | "region" | "saved")
                    ) || m.values().any(raw_selector)
                }
                Value::Array(a) => a.iter().any(raw_selector),
                _ => false,
            }
        }
        if self.op() != "move"
            || self.command["weights"]
                .as_object()
                .is_some_and(|m| !m.is_empty())
            || self.command["motion"]["kind"] == "slide"
        {
            return true;
        }
        let input = self.input.as_ref().unwrap();
        if input["op"] == "selector_apply" {
            return input.get("selection_ref").is_some()
                || raw_selector(&input["expr"])
                || input["fixed"].as_array().is_some_and(|v| !v.is_empty());
        }
        let spec = &input["spec"];
        !matches!(
            spec["mode"].as_str(),
            Some("part" | "box" | "lasso" | "brush")
        ) || spec["fixed"].as_array().is_some_and(|v| !v.is_empty())
    }

    fn resolve(&self, previous: &[Node], positions: &BTreeMap<String, usize>) -> Result<Value> {
        let mut command = self.command.clone();
        for link in &self.links {
            let source = previous[positions[&link.from]].cache.as_ref().unwrap();
            let value = if let Some(path) = link.pointer.strip_prefix("/command/") {
                source.command.pointer(&format!("/{path}"))
            } else if let Some(path) = link.pointer.strip_prefix("/result/") {
                source.result.pointer(&format!("/{path}"))
            } else {
                None
            };
            let value = value.filter(|v| v.is_number()).ok_or_else(|| {
                Error::new("unresolved", "parameter link does not point at a numeric output").details(json!({"id":self.id,"link":link,"candidates":[{"op":"stack_query","id":link.from}]}))
            })?;
            *command.pointer_mut(&link.target).unwrap() = value.clone();
        }
        Ok(command)
    }
}

#[derive(Clone)]
struct Node {
    spec: Arc<Spec>,
    key: Option<Key>,
    revision: usize,
    // Preserve even while disabled; re-enabling must not adopt new indices.
    binding: Option<Arc<Value>>,
    cache: Option<Arc<Computed>>,
    blocked: Vec<String>,
}

// Stamps are positions in the append-only *session* log, not stack indices.
// Branches in one session therefore cannot accidentally share an edit stamp.
type Inputs = BTreeMap<String, usize>;
type Stamp = (String, usize);
struct Computed {
    generation: usize,
    dependencies: Inputs,
    barrier: Option<Stamp>,
    terminal: Option<String>,
    command: Value,
    result: Value,
    frame: Value,
    output: Arc<Revision>,
    local: bool,
}

impl Node {
    fn new(spec: Spec, revision: usize) -> Result<Self> {
        let key = spec.validate()?;
        Ok(Self {
            spec: Arc::new(spec),
            key,
            revision,
            binding: None,
            cache: None,
            blocked: vec![],
        })
    }

    fn same(&self, other: &Self) -> bool {
        self.spec == other.spec
            && self.binding == other.binding
            && (!self.spec.frozen
                || self.cache.as_ref().map(|v| v.generation)
                    == other.cache.as_ref().map(|v| v.generation))
    }

    fn status(&self) -> &'static str {
        if !self.spec.enabled {
            "disabled"
        } else if !self.blocked.is_empty() {
            "blocked"
        } else if self.spec.frozen {
            "frozen"
        } else {
            "evaluated"
        }
    }

    fn report(&self, detail: bool) -> Value {
        let cache = self.cache.as_deref();
        let mut out = json!({"id":self.spec.id,"type":self.spec.op(),"key":self.key,"revision":self.revision,
            "generation":cache.map(|v| v.generation),"enabled":self.spec.enabled,"frozen":self.spec.frozen,
            "status":self.status(),"depends_on":self.spec.depends_on,"dependencies":cache.map(|v|&v.dependencies),
            "error":if self.blocked.is_empty(){Value::Null}else{json!({"code":"dependency_disabled","ids":self.blocked})}});
        if detail {
            out["spec"] = json!(self.spec);
            out["binding"] = json!(self.binding);
            if let Some(c) = cache {
                out["command"] = c.command.clone();
                out["result"] = c.result.clone();
                out["local_to_world_mm"] = c.frame.clone();
                out["scope"] = json!(if c.local { "primitive" } else { "scene" });
            }
        }
        out
    }
}

// Track ancestry without retaining an extra copy of every scene on a branch.
struct Version {
    revision: usize,
    parents: [Option<Arc<Version>>; 2],
}

#[derive(Clone)]
pub(super) struct Stack {
    root: Arc<Revision>,
    version: Option<Arc<Version>>,
    nodes: Vec<Node>,
    deleted: BTreeSet<String>,
    detached: bool,
}

impl Stack {
    fn from_revision(rev: &Arc<Revision>) -> Self {
        rev.stack.as_deref().cloned().unwrap_or_else(|| Self {
            root: rev.clone(),
            version: None,
            nodes: vec![],
            deleted: BTreeSet::new(),
            detached: false,
        })
    }

    pub(super) fn detached(self: &Arc<Self>) -> Arc<Self> {
        if self.detached {
            return self.clone();
        }
        Arc::new(Self {
            detached: true,
            ..(**self).clone()
        })
    }

    pub(super) fn document(&self) -> Value {
        // Commands and results are reconstructed by replay, not trusted cache
        // payloads. Persist the graph edges and the evidence for indexed inputs.
        let mut doc = json!({"deleted":self.deleted,"detached":self.detached,"revision":self.version.as_ref().map(|v|v.revision),
            "root_source":self.root.source.as_ref().map(|s|s.fingerprint().to_string())});
        doc["nodes"] = Value::Array(
            self.nodes
                .iter()
                .map(|n| {
                    let mut row = n.report(false);
                    row["spec"] = json!(n.spec);
                    row["binding"] = json!(n.binding);
                    row
                })
                .collect(),
        );
        doc
    }

    fn find(&self, id: &str) -> Result<usize> {
        self.nodes
            .iter()
            .position(|n| n.spec.id == id)
            .ok_or_else(|| bad(format!("unknown stack operation {id}")))
    }

    fn descends_from(&self, base: &Self) -> bool {
        if !Arc::ptr_eq(&self.root, &base.root) {
            return false;
        }
        let Some(target) = &base.version else {
            return true;
        };
        let mut pending: Vec<_> = self.version.iter().collect();
        let mut seen = BTreeSet::new();
        while let Some(v) = pending.pop() {
            if Arc::ptr_eq(v, target) {
                return true;
            }
            if v.revision > target.revision && seen.insert(v.revision) {
                pending.extend(v.parents.iter().flatten());
            }
        }
        false
    }

    fn available(&self, id: &str) -> Result<()> {
        if self.deleted.contains(id) || self.nodes.iter().any(|n| n.spec.id == id) {
            return Err(bad(format!("operation ID already allocated: {id}")));
        }
        Ok(())
    }

    fn order(&self) -> Vec<&str> {
        self.nodes.iter().map(|n| n.spec.id.as_str()).collect()
    }

    // A stack establishes evaluation order. An explicit dependency on a later
    // item conflicts with that order, even when it belongs to a different key.
    fn validate_order(&self) -> Result<BTreeMap<String, usize>> {
        let positions: BTreeMap<_, _> = self
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.spec.id.clone(), i))
            .collect();
        for (i, node) in self.nodes.iter().enumerate() {
            for dep in node.spec.dependencies() {
                let Some(&j) = positions.get(dep) else {
                    return Err(Error::new("unresolved", "missing stack dependency").details(json!({"id":node.spec.id,"dependency":dep,"candidates":self.order(),"rebind":"stack_edit depends_on / links"})));
                };
                if j >= i {
                    return Err(Error::new(
                        "dependency_cycle",
                        "dependency contradicts stack order",
                    )
                    .details(
                        json!({"id":node.spec.id,"dependency":dep,"cycle":&self.order()[i..=j]}),
                    ));
                }
            }
        }
        Ok(positions)
    }

    fn evaluate(&mut self, revision: usize) -> Result<(Arc<Revision>, Value)> {
        let positions = self.validate_order()?;
        let mut state = Evaluation::new(self.root.clone());
        let mut evaluated = Vec::new();
        let mut reused = Vec::new();
        let mut blocked = Vec::new();
        for i in 0..self.nodes.len() {
            let (previous, rest) = self.nodes.split_at_mut(i);
            let node = &mut rest[0];
            let id = &node.spec.id;
            node.blocked.clear();
            if !node.spec.enabled {
                node.cache = None;
                continue;
            }
            node.blocked.extend(
                node.spec
                    .dependencies()
                    .filter(|dep| previous[positions[*dep]].cache.is_none())
                    .cloned()
                    .collect::<BTreeSet<_>>(),
            );
            if !node.blocked.is_empty() && !node.spec.frozen {
                if node.key.is_some() && node.binding.is_none() {
                    return Err(Error::new("unresolved","cannot establish an input binding while its producer is disabled").part(id)
                        .details(json!({"id":id,"blocked":node.blocked,"rebind":"enable producers before adding or replacing an indexed input"})));
                }
                node.cache = None;
                blocked.push(id.clone());
                continue;
            }
            node.blocked.clear();
            let local = state.local(node);
            let mut dependencies = state.parents(previous, node.key.filter(|_| local));
            for dep in node.spec.dependencies() {
                if let Some(c) = &previous[positions[dep]].cache {
                    dependencies.insert(dep.clone(), c.generation);
                }
            }
            let terminal = if local {
                None
            } else {
                state
                    .heads
                    .values()
                    .max()
                    .map(|&j| previous[j].spec.id.clone())
            };
            let hit = node.cache.as_ref().is_some_and(|c| {
                c.local == local && c.dependencies == dependencies && c.terminal == terminal
            });
            if node.spec.frozen && !hit {
                let cache = node
                    .cache
                    .as_ref()
                    .ok_or_else(|| bad("only evaluated operations may be frozen"))?;
                if !local || !cache.local || cache.barrier != state.barrier(previous) {
                    return Err(Error::new(
                        "frozen_input",
                        "unfreeze before changing a scene boundary",
                    )
                    .part(id));
                }
                // The cached result contains the entire primitive, not an edit
                // replayed on a new topology. Never freeze across a remapping.
                let start = state.start(previous, node.key);
                state.bind(node, &start)?;
            }
            if hit || node.spec.frozen {
                reused.push(node.spec.id.clone());
            } else {
                let start = state.start(previous, node.key.filter(|_| local));
                state.bind(node, &start)?;
                let command = node.spec.resolve(previous, &positions)?;
                let mut trial = Session {
                    current: start,
                    ..Session::default()
                };
                let run = |trial: &mut Session, c: &Value| {
                    trial.dispatch(c, true).map_err(|mut e| {
                        e.message = format!("stack {}: {}", node.spec.id, e.message);
                        if e.part_id.is_none() {
                            e.part_id = Some(node.spec.id.clone());
                        }
                        e
                    })
                };
                if let Some(input) = &node.spec.input {
                    run(&mut trial, input)?;
                }
                let frame = match node.key {
                    Some(k) => json!(trial.current.src()?.world(k.node)?),
                    None => Value::Null,
                };
                let result = run(&mut trial, &command)?;
                node.cache = Some(Arc::new(Computed {
                    generation: revision,
                    dependencies,
                    barrier: state.barrier(previous),
                    terminal,
                    command,
                    result,
                    frame,
                    output: trial.current,
                    local,
                }));
                evaluated.push(node.spec.id.clone());
            }
            state.advance(i, node);
        }
        let output = state.start(&self.nodes, None);
        Ok((
            output,
            json!({"evaluated":evaluated,"reused":reused,"blocked":blocked,"revision":revision,"order":self.order()}),
        ))
    }
}

// Scene-wide operations form barriers. Between two barriers we need just the
// last computed patch per key, irrespective of how many operations are cached.
struct Evaluation {
    base: Arc<Revision>,
    global: Option<usize>,
    heads: BTreeMap<Key, usize>,
    scene: Option<Stamp>,
    native: Option<Stamp>,
    topology: BTreeMap<Key, Stamp>,
}

impl Evaluation {
    fn new(base: Arc<Revision>) -> Self {
        Self {
            base,
            global: None,
            heads: BTreeMap::new(),
            scene: None,
            native: None,
            topology: BTreeMap::new(),
        }
    }

    fn local(&self, node: &Node) -> bool {
        let Some(key) = node.key else { return false };
        let Some(input) = &node.spec.input else {
            return false;
        };
        // Assembly clearance and candidate ranking depend on the whole scene.
        !fillet::edits(node.spec.op())
            && self.base.paths.is_empty()
            && self.base.view.constraints.is_empty()
            && input["op"] != "selector_apply"
            && node
                .spec
                .command
                .pointer("/motion/spec/action/target")
                .is_none()
            && self.base.view.frozen.is_none()
            && !matches!(
                input["spec"]["mode"].as_str(),
                Some("box" | "lasso" | "brush")
            )
            && match node.spec.op() {
                "mesh_edit" => {
                    self.base.selections.is_empty()
                        && !self.base.view.bindings.values().any(|b| b.key == key)
                        && self
                            .base
                            .changes
                            .get(&key)
                            .is_none_or(|p| p.rows.is_empty())
                        && !matches!(
                            node.spec.command["action"]["kind"].as_str(),
                            Some("repair_weights" | "repair_uv")
                        )
                }
                "adaptive_refine" => false,
                "rebuild" => self.base.selections.is_empty(),
                _ => true,
            }
    }

    fn parents(&self, nodes: &[Node], only: Option<Key>) -> Inputs {
        self.global
            .iter()
            .chain(
                self.heads
                    .iter()
                    .filter_map(|(key, v)| (only.is_none_or(|k| k == *key)).then_some(v)),
            )
            .map(|&i| {
                (
                    nodes[i].spec.id.clone(),
                    nodes[i].cache.as_ref().unwrap().generation,
                )
            })
            .collect()
    }

    fn barrier(&self, nodes: &[Node]) -> Option<Stamp> {
        self.global.map(|i| {
            (
                nodes[i].spec.id.clone(),
                nodes[i].cache.as_ref().unwrap().generation,
            )
        })
    }

    fn start(&self, nodes: &[Node], only: Option<Key>) -> Arc<Revision> {
        let output = |i: usize| nodes[i].cache.as_ref().unwrap().output.clone();
        if let Some(key) = only {
            return self
                .heads
                .get(&key)
                .map(|&i| output(i))
                .unwrap_or_else(|| self.base.clone());
        }
        let Some(&last) = self.heads.values().max() else {
            return self.base.clone();
        };
        let mut current = output(last);
        for (key, &i) in &self.heads {
            if i != last
                && let Some(patch) = output(i).changes.get(key)
            {
                Arc::make_mut(&mut current)
                    .changes
                    .insert(*key, patch.clone());
            }
        }
        current
    }

    fn advance(&mut self, i: usize, node: &Node) {
        let c = node.cache.as_ref().unwrap();
        if c.local {
            self.heads.insert(node.key.unwrap(), i);
        } else {
            self.global = Some(i);
            self.heads.clear();
            self.base = c.output.clone();
        }
        let stamp = || (node.spec.id.clone(), c.generation);
        match node.spec.op() {
            "native_edit" | "solve_constraints" => {
                self.native = Some(stamp());
                if c.result["rebind_required"] == true {
                    self.scene = Some(stamp());
                }
            }
            "node_edit" | "form" | "blockout" => self.scene = Some(stamp()),
            "move" | "set_positions" | "redline_edit" | "asset_edit" => {}
            name if fillet::edits(name) && !fillet::topology(name) => {}
            _ => {
                if let Some(k) = node.key {
                    self.topology.insert(k, stamp());
                }
            }
        }
    }

    fn bind(&self, node: &mut Node, rev: &Revision) -> Result<()> {
        let spec = &node.spec;
        let mut witness = json!({"scene":self.scene});
        if node.binding.is_some() && rev.source.is_none() {
            return Err(Error::new("unresolved","operation source is no longer available").part(&spec.id)
                .details(json!({"status":"unresolved","id":spec.id,"candidates":[],"rebind":"enable the source operation before reselecting"})));
        }
        if let Some(k) = node.key {
            let src = rev.src()?;
            let n = &src.doc["nodes"][k.node];
            witness["object"] = json!({"key":k,"name":n["name"],"mesh":n["mesh"]});
            if spec.indexed() {
                witness["origin"] = json!({"topology":self.topology.get(&k),"native":self.native});
                if node.binding.is_none() || src.binding(k).is_ok() {
                    let g = src.geometry(k, &rev.changes)?;
                    let mut hash =
                        crate::material::fingerprint(&(g.faces.len() as u64).to_le_bytes());
                    for &v in g.faces.iter().flatten().chain(&g.removed) {
                        hash = crate::material::extend_fingerprint(hash, &(v as u64).to_le_bytes());
                    }
                    witness["topology"] = json!({"vertices":g.points.len(),"faces":g.faces.len(),"fingerprint":format!("{hash:016x}")});
                }
            }
        } else if spec.op() == "node_edit" {
            let id = spec.command["node"].as_u64().unwrap() as usize;
            witness["object"] = json!({"node":id,"name":rev.src()?.doc["nodes"][id]["name"]});
        } else if matches!(spec.op(), "native_edit" | "solve_constraints") {
            let doc = &rev
                .native
                .as_ref()
                .ok_or_else(|| bad("native_open required"))?
                .doc;
            let mut owners = vec![];
            let changes = spec.command["changes"].as_array().into_iter().flatten();
            let variables = spec.command["variables"]
                .as_object()
                .into_iter()
                .flat_map(|m| m.values());
            for change in changes.chain(variables) {
                let pointer = change["pointer"]
                    .as_str()
                    .ok_or_else(|| bad("missing native pointer"))?;
                for (i, _) in pointer.match_indices('/') {
                    if let Some(v) = doc.pointer(&pointer[..i]) {
                        if let Some(a) = v.as_array() {
                            owners.push(json!({"length":a.len()}));
                        }
                        if let Some(id) = v.get("part_id").or_else(|| v.get("id")) {
                            owners.push(id.clone());
                        }
                    }
                }
            }
            witness["owners"] = Value::Array(owners);
        } else {
            return Ok(());
        }
        if let Some(binding) = &node.binding {
            if **binding != witness {
                let keys = asset::keys(rev.src()?)?;
                return Err(Error::new("unresolved", "operation input provenance changed; inspect and explicitly rebind").part(&spec.id).details(json!({
                    "status":"unresolved","id":spec.id,"previous":binding,"actual":witness,"candidates":keys,
                    "rebind":{"op":"stack_edit","id":spec.id,"rebind":true},"suggestions":["disable this operation before changing its producer; inspect candidates and replace the input before enabling it"]
                })));
            }
        } else {
            node.binding = Some(Arc::new(witness));
        }
        Ok(())
    }
}
fn conflict(message: &str, ids: &[&str]) -> Error {
    Error::new("merge_conflict", message).details(json!({"ids":ids,"suggestions":["compare branches; edit or restore the conflicting operations first"]}))
}

impl Stack {
    fn compare(&self, old: &Self) -> Value {
        let mut added = vec![];
        let mut changed = vec![];
        let mut removed = vec![];
        let mut recomputed = vec![];
        for n in &self.nodes {
            let id = &n.spec.id;
            match old.nodes.iter().find(|p| p.spec.id == *id) {
                None => added.push(id),
                Some(previous) if !previous.same(n) => changed.push(id),
                Some(previous)
                    if previous.cache.as_ref().map(|v| v.generation)
                        != n.cache.as_ref().map(|v| v.generation) =>
                {
                    recomputed.push(id)
                }
                _ => {}
            }
        }
        for n in &old.nodes {
            if !self.nodes.iter().any(|p| p.spec.id == n.spec.id) {
                removed.push(&n.spec.id);
            }
        }
        json!({"added":added,"changed":changed,"removed":removed,"recomputed":recomputed,"before":old.order(),"after":self.order(),"common_root":Arc::ptr_eq(&self.root,&old.root),"detached":self.detached||old.detached})
    }

    // Three-way merge by ID, not by vector offsets. Accept one-sided reorders
    // and append-only independent additions. Ambiguous orders are conflicts.
    fn merge(&mut self, base: &Self, incoming: &Self) -> Result<()> {
        if !self.descends_from(base)
            || !incoming.descends_from(base)
            || incoming.detached
            || base.detached
        {
            return Err(conflict("branches must share an attached stack root", &[]));
        }
        let before = base.validate_order()?;
        let ours = self.validate_order()?;
        let theirs = incoming.validate_order()?;
        let mut nodes = BTreeMap::new();
        let mut conflicts = vec![];
        for prior in &base.nodes {
            let id = &prior.spec.id;
            let a = ours.get(id).map(|&i| &self.nodes[i]);
            let b = theirs.get(id).map(|&i| &incoming.nodes[i]);
            let chosen = match (a, b) {
                (Some(x), Some(y)) if x.same(y) || y.same(prior) => Some(x),
                (Some(x), Some(y)) if x.same(prior) => Some(y),
                (None, None) => None,
                (Some(n), None) | (None, Some(n)) if n.same(prior) => None,
                _ => {
                    conflicts.push(id.as_str());
                    None
                }
            };
            if let Some(n) = chosen {
                nodes.insert(id.clone(), n.clone());
            }
        }
        if !conflicts.is_empty() {
            return Err(conflict(
                "both branches changed the same operation",
                &conflicts,
            ));
        }
        let existing = |s: &Self| {
            s.nodes
                .iter()
                .filter(|n| nodes.contains_key(&n.spec.id))
                .map(|n| n.spec.id.clone())
                .collect::<Vec<_>>()
        };
        let initial = existing(base);
        let a = existing(self);
        let b = existing(incoming);
        let mut order = if a == b || b == initial {
            a
        } else if a == initial {
            b
        } else {
            return Err(conflict("divergent operation order", &[]));
        };
        let appended = |s: &Self| {
            s.nodes
                .iter()
                .filter(|n| !before.contains_key(&n.spec.id))
                .map(|n| n.spec.id.clone())
                .collect::<Vec<_>>()
        };
        let left = appended(self);
        let right = appended(incoming);
        let inserted = |s: &Self| {
            s.nodes
                .iter()
                .skip_while(|n| before.contains_key(&n.spec.id))
                .any(|n| before.contains_key(&n.spec.id))
        };
        if inserted(self) || inserted(incoming) {
            return Err(conflict(
                "merge requires additions after existing operations",
                &[],
            ));
        }
        if left != right && left.iter().any(|id| theirs.contains_key(id)) {
            return Err(conflict(
                "ambiguous order of shared additions; use a more recent common base",
                &[],
            ));
        }
        for id in &left {
            let x = &self.nodes[ours[id]];
            if incoming.deleted.contains(id)
                || theirs.get(id).is_some_and(|&i| !x.same(&incoming.nodes[i]))
            {
                return Err(conflict("incompatible operation ID allocation", &[id]));
            }
            for other in right.iter().filter(|k| !ours.contains_key(*k)) {
                let y = &incoming.nodes[theirs[other]];
                if !theirs.contains_key(id)
                    && (x.key.is_none() || y.key.is_none() || x.key == y.key)
                {
                    return Err(conflict(
                        "concurrent additions write overlapping scopes",
                        &[id, other],
                    ));
                }
            }
            nodes.insert(id.clone(), x.clone());
            order.push(id.clone());
        }
        for id in right {
            if self.deleted.contains(&id) {
                return Err(conflict("incoming ID was deleted", &[&id]));
            }
            if !nodes.contains_key(&id) {
                nodes.insert(id.clone(), incoming.nodes[theirs[&id]].clone());
                order.push(id);
            }
        }
        self.nodes = order.iter().map(|id| nodes.remove(id).unwrap()).collect();
        self.deleted.extend(incoming.deleted.iter().cloned());
        Ok(())
    }
}

impl Op {
    pub(super) fn run(self, session: &mut Session) -> Result<Value> {
        let current = &session.current;
        if let Self::Restore { name } = self {
            return session.step(Command::Undo { name: Some(name) });
        }
        if let Self::Query {
            id,
            key,
            offset,
            limit,
        } = self
        {
            let offset = offset.unwrap_or(0);
            let limit = limit.unwrap_or(50);
            if !(1..=512).contains(&limit) {
                return Err(bad("stack_query limit must be 1..512"));
            }
            let graph = current.stack.as_deref();
            let matching = graph.into_iter().flat_map(|s| s.nodes.iter()).filter(|n| {
                id.as_ref().is_none_or(|x| x == &n.spec.id) && key.is_none_or(|k| Some(k) == n.key)
            });
            let total = matching.clone().count();
            if id.is_some() && total == 0 {
                return Err(bad("unknown stack operation or key"));
            }
            let nodes = matching
                .skip(offset)
                .take(limit)
                .map(|n| n.report(id.is_some()))
                .collect::<Vec<_>>();
            let end = offset + nodes.len();
            return Ok(
                json!({"nodes":nodes,"total":total,"next":(end < total).then_some(end),"detached":graph.is_some_and(|s|s.detached),"versions":session.marks.keys().collect::<Vec<_>>()}),
            );
        }
        let marked = |name: &str| {
            session
                .marks
                .get(name)
                .map(Stack::from_revision)
                .ok_or_else(|| bad(format!("unknown version {name}")))
        };
        if let Self::Compare { name } = self {
            let old = marked(&name)?;
            let mut report = Stack::from_revision(current).compare(&old);
            report["name"] = json!(name);
            report["geometry"] = Value::Array(session.geometry_diff(&name)?);
            return Ok(report);
        }
        if matches!(self, Self::Apply {}) {
            let stack = current
                .stack
                .as_deref()
                .ok_or_else(|| bad("no operation stack"))?;
            if stack.nodes.iter().any(|n| !n.blocked.is_empty()) {
                return Err(bad(
                    "resolve blocked dependencies before applying the stack",
                ));
            }
            let result = json!({"applied":stack.nodes.iter().filter(|n|n.spec.enabled).map(|n|&n.spec.id).collect::<Vec<_>>(),"disabled":stack.nodes.iter().filter(|n|!n.spec.enabled).map(|n|&n.spec.id).collect::<Vec<_>>()});
            session.revise().stack = None;
            return Ok(result);
        }
        let mut graph = Stack::from_revision(current);
        if graph.detached {
            return Err(Error::new(
                "stack_detached",
                "direct edits followed the stack; undo those edits or stack_apply to keep them and start a new stack",
            ));
        }
        let revision = session.log.len() + 1;
        let mut other_parent = None;
        match self {
            Self::Add {
                id,
                command,
                input,
                depends_on,
                links,
            } => {
                graph.available(&id)?;
                graph.nodes.push(Node::new(
                    Spec {
                        id,
                        command,
                        input,
                        depends_on,
                        links,
                        enabled: true,
                        frozen: false,
                    },
                    revision,
                )?);
            }
            Self::Edit {
                id,
                command,
                input,
                enabled,
                depends_on,
                links,
                rebind,
            } => {
                let i = graph.find(&id)?;
                let n = &mut graph.nodes[i];
                if n.spec.frozen {
                    return Err(bad("unfreeze before editing"));
                }
                if input.is_some() && !enabled.unwrap_or(n.spec.enabled) {
                    return Err(bad("replace an input while enabling its operation"));
                }
                let s = Arc::make_mut(&mut n.spec);
                if let Some(c) = command {
                    if c["op"] != s.command["op"] {
                        return Err(bad("replace parameters using the same operation type"));
                    }
                    s.command = c;
                }
                if let Some(input) = input {
                    s.input = Some(input);
                    n.binding = None;
                }
                if let Some(enabled) = enabled {
                    s.enabled = enabled;
                }
                if let Some(deps) = depends_on {
                    s.depends_on = deps;
                }
                if let Some(links) = links {
                    s.links = links;
                }
                if rebind {
                    if !s.enabled {
                        return Err(bad("rebind when enabling the operation"));
                    }
                    n.binding = None;
                }
                if *s == *current.stack.as_ref().unwrap().nodes[i].spec && !rebind {
                    return Err(bad("no change to operation"));
                }
                n.key = s.validate()?;
                n.cache = None;
                n.revision = revision;
            }
            Self::Delete { id } => {
                let i = graph.find(&id)?;
                if graph.nodes[i].spec.frozen {
                    return Err(bad("unfreeze before deleting"));
                }
                graph.nodes.remove(i);
                graph.deleted.insert(id);
            }
            Self::Duplicate { id, new_id, input } => {
                let i = graph.find(&id)?;
                graph.available(&new_id)?;
                let original = &graph.nodes[i];
                let mut spec = (*original.spec).clone();
                spec.id = new_id;
                spec.frozen = false;
                let binding = if let Some(input) = input {
                    spec.input = Some(input);
                    None
                } else {
                    original.binding.clone()
                };
                let mut n = Node::new(spec, revision)?;
                n.binding = binding;
                graph.nodes.insert(i + 1, n);
            }
            Self::Reorder { order } => {
                if order.len() != graph.nodes.len() {
                    return Err(bad("order must contain every operation exactly once"));
                }
                let mut by_id = graph
                    .nodes
                    .drain(..)
                    .map(|n| (n.spec.id.clone(), n))
                    .collect::<BTreeMap<_, _>>();
                for id in order {
                    graph.nodes.push(
                        by_id
                            .remove(&id)
                            .ok_or_else(|| bad(format!("unknown or repeated operation {id}")))?,
                    );
                }
            }
            Self::Freeze { id, frozen } => {
                let i = graph.find(&id)?;
                let n = &mut graph.nodes[i];
                if n.spec.frozen == frozen || n.cache.is_none() {
                    return Err(bad("freeze or unfreeze an evaluated operation"));
                }
                Arc::make_mut(&mut n.spec).frozen = frozen;
                n.revision = revision;
                if !frozen {
                    n.cache = None;
                }
            }
            Self::Merge { base, name } => {
                let incoming = marked(&name)?;
                graph.merge(&marked(&base)?, &incoming)?;
                other_parent = incoming.version;
            }
            _ => unreachable!(),
        }
        let (mut output, result) = graph.evaluate(revision)?;
        graph.version = Some(Arc::new(Version {
            revision,
            parents: [graph.version.take(), other_parent],
        }));
        Arc::make_mut(&mut output).stack = Some(Arc::new(graph));
        session.future.clear();
        session
            .history
            .push(std::mem::replace(&mut session.current, output));
        Ok(result)
    }
}

pub(super) fn describe(name: &str) -> Value {
    let id = json!({"type":"string","minLength":1});
    let key = json!({"type":"object","properties":{"node":{"type":"integer","minimum":0},"primitive":{"type":"integer","minimum":0}},"required":["node","primitive"],"additionalProperties":false});
    let input = json!({"type":"object","properties":{"op":{"enum":["region","modify_region","selector_apply"]}},"required":["op"],"description":"An independent selection command with an explicit key, required only for regional commands."});
    let mut command = json!({"type":"object","properties":{"op":{"enum":["move","set_positions","rebuild","retopology","mesh_edit","adaptive_refine","node_edit","native_edit","redline_edit","blockout","form","asset_edit","heal_mesh","solve_constraints"]}},"required":["op"],"description":"Complete modeling command. World coordinates in mm; native_edit uses native units. Fillet edits require an independent input and cannot preview or render."});
    command["properties"]["op"]["enum"]
        .as_array_mut()
        .unwrap()
        .extend(
            fillet::OPS
                .iter()
                .filter(|name| fillet::edits(name))
                .map(|name| json!(name)),
        );
    let ids = json!({"type":"array","uniqueItems":true,"items":id});
    let links = json!({"type":"array","items":{"type":"object","properties":{"from":id,"pointer":{"type":"string","pattern":"^/(command|result)/"},"target":{"type":"string","pattern":"^/"}},"additionalProperties":false,"required":["from","pointer","target"]}});
    let part = json!({"op":"modify_region","spec":{"key":{"node":0,"primitive":0},"mode":"part"}});
    let motion = json!({"op":"move","motion":{"kind":"translate","delta_mm":[0,2,0]}});
    let (description, mut properties, mut required, mut example) = match name {
        "stack_add" => (
            "Append a stable-ID operation; inputs are evaluated on the corresponding primitive. Links copy numeric parameters or results from earlier nodes.",
            json!({"id":id,"command":command,"input":input,"depends_on":ids,"links":links}),
            vec!["id", "command"],
            json!({"id":"lift","input":part,"command":motion}),
        ),
        "stack_edit" => (
            "Replace parameters, input or dependencies, or toggle evaluation. Use rebind only after inspecting changed indices.",
            json!({"id":id,"command":command,"input":input,"depends_on":ids,"links":links,"enabled":{"type":"boolean"},"rebind":{"type":"boolean","default":false}}),
            vec!["id"],
            json!({"id":"lift","enabled":false}),
        ),
        "stack_duplicate" => (
            "Duplicate after its original, optionally on a different selection.",
            json!({"id":id,"new_id":id,"input":input}),
            vec!["id", "new_id"],
            json!({"id":"lift","new_id":"second"}),
        ),
        "stack_reorder" => (
            "Supply every ID once, dependencies first.",
            json!({"order":ids}),
            vec!["order"],
            json!({"order":["second","lift"]}),
        ),
        "stack_delete" => (
            "Remove an unreferenced operation and reserve its ID.",
            json!({"id":id}),
            vec!["id"],
            json!({"id":"lift"}),
        ),
        "stack_freeze" => (
            "Pin an evaluated output or unfreeze it and resume evaluation.",
            json!({"id":id,"frozen":{"type":"boolean"}}),
            vec!["id", "frozen"],
            json!({"id":"lift","frozen":true}),
        ),
        "stack_apply" => (
            "Commit visible geometry as the next modeling base, retaining undo history.",
            json!({}),
            vec![],
            json!({}),
        ),
        "stack_query" => (
            "List paged operations, dependencies and generations; use id for resolved command, provenance and computed result.",
            json!({"id":id,"key":key,"offset":{"type":"integer","minimum":0,"default":0},"limit":{"type":"integer","minimum":1,"maximum":512,"default":50}}),
            vec![],
            json!({"limit":20}),
        ),
        "stack_compare" => (
            "Compare the current graph and geometry to a named checkpoint or branch.",
            json!({"name":id}),
            vec!["name"],
            json!({"name":"base"}),
        ),
        "stack_merge" => (
            "Three-way merge compatible stack changes using two existing marks and the active branch.",
            json!({"name":id,"base":id}),
            vec!["base", "name"],
            json!({"base":"base","name":"alternative"}),
        ),
        "stack_restore" => (
            "Restore the full revision and stack from a branch or checkpoint.",
            json!({"name":id}),
            vec!["name"],
            json!({"name":"base"}),
        ),
        _ => unreachable!(),
    };
    properties["op"] = json!({"const":name});
    example["op"] = json!(name);
    required.push("op");
    let write = !matches!(name, "stack_query" | "stack_compare");
    json!({"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false},
        "example":example,"changes_topology":write && name != "stack_apply","undoable":write,
        "preconditions":"For modeling, open or create a source matching the nested operation. A direct edit outside a live stack requires undo or stack_apply before further stack changes.",
        "error_codes":["invalid_studio","unresolved","dependency_cycle","merge_conflict","frozen_input","stack_detached"]})
}
