//! One session per stdio connection. Only JSON-RPC responses go to stdout.
mod catalog;
use crate::{
    cli,
    error::{Error, Result},
    scene::Scene,
    script,
};
use catalog::catalog;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, Write},
    path::PathBuf,
    rc::Rc,
};
fn bad(e: impl std::fmt::Display) -> Error {
    Error::new("invalid_tool_input", e.to_string())
}
fn string<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key]
        .as_str()
        .ok_or_else(|| bad(format!("expected string {key}")))
}
fn project_path(v: &Value) -> Result<PathBuf> {
    let path = PathBuf::from(string(v, "path")?);
    if path.extension().is_none_or(|s| s != "json") {
        return Err(bad("session project requires .json"));
    }
    std::path::absolute(path).map_err(bad)
}
struct Project {
    path: PathBuf,
    doc: Rc<Value>,
    marks: BTreeMap<String, Rc<Value>>,
    history: Vec<Rc<Value>>,
    scene: Scene,
    inputs: Option<(u64, u64)>,
}
fn inspected(scene: &mut Scene, path: &std::path::Path) -> Result<Value> {
    let pose = crate::skinning::apply(scene, false)?;
    crate::inspection(scene, path, pose)
}
fn source(path: &std::path::Path, doc: &Value) -> Result<script::Source> {
    script::expand(path, serde_json::to_vec_pretty(doc).map_err(bad)?)
}
fn evaluate(path: &std::path::Path, doc: &Value) -> Result<(Scene, Option<(u64, u64)>)> {
    let s = source(path, doc)?;
    let inputs = s.external.then_some((s.fingerprint, s.deps));
    Ok((Scene::incremental(s, path)?, inputs))
}
impl Project {
    fn current_source(&self) -> Result<Option<script::Source>> {
        let Some(expected) = self.inputs else {
            return Ok(None);
        };
        let s = source(&self.path, &self.doc)?;
        if expected != (s.fingerprint, s.deps) {
            return Err(Error::new(
                "changed_dependency",
                "project inputs changed, reload before editing, rendering or publishing",
            ));
        }
        Ok(Some(s))
    }
    fn isolated(&self, checked: Option<script::Source>) -> Result<Scene> {
        let s = match checked {
            Some(s) => s,
            None => source(&self.path, &self.doc)?,
        };
        Scene::incremental(s, &self.path)
    }
}
#[derive(Default)]
struct Session {
    feedback: crate::feedback::Feedback,
    project: Option<Project>,
    studio: crate::studio::Session,
}
impl Session {
    fn dispatch(&mut self, name: &str, a: Value, raw: Option<&Value>) -> Result<(bool, Value)> {
        match name {
            "configure" => return Ok((false, self.feedback.configure(a)?)),
            "details" => return Ok((false, self.feedback.details(a)?)),
            _ => {}
        }
        if name == "skills" {
            return self.call(name, a).map(|v| (false, v));
        }
        let opts = self.feedback.options(raw, &a)?;
        let input = crate::material::fingerprint(&serde_json::to_vec(&(name, &a)).map_err(bad)?);
        let prior = self.studio.identity();
        let part = a
            .get("part_id")
            .or_else(|| a.get("id"))
            .or_else(|| a.get("material"))
            .cloned();
        let (failure, v) = match self.call(name, a) {
            Ok(v) => (false, v),
            Err(e) => (true, json!({"error":e})),
        };
        let changed = !failure
            && (matches!(
                name,
                "new"
                    | "load"
                    | "undo"
                    | "topo_edit"
                    | "sculpt_stroke"
                    | "material_edit"
                    | "scene_edit"
            ) || name == "studio" && self.studio.identity() != prior);
        let mut result = self.feedback.present(name, input, opts, changed, v);
        if changed
            && result.get("rev").is_some()
            && let Some(id) = part
        {
            result["changed"] = json!([id]);
        }
        Ok((failure, result))
    }
    fn call(&mut self, name: &str, mut a: Value) -> Result<Value> {
        if name == "skills" {
            if a.get("operation").is_some() && a.as_object().unwrap().len() == 1 {
                let op = string(&a, "operation")?;
                return catalog()["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|t| t["name"] == op)
                    .cloned()
                    .ok_or_else(|| bad(format!("unknown tool {op}")));
            }
            if a != json!({}) {
                return Err(bad("skills accepts optional operation"));
            }
            return Ok(json!({"name":crate::MACHINE,"markdown":crate::guide::SKILL}));
        }
        if crate::studio::discovery::direct(name) {
            return crate::studio::discovery::call(&mut self.studio, name, a);
        }
        if crate::studio::exchange::game::is_tool(name) {
            return crate::studio::exchange::game::call(name, a);
        }
        if name == "exchange" {
            return crate::studio::exchange::run(a);
        }
        if name == "texture" {
            return crate::precision::job(string(&a, "path")?.as_ref());
        }
        if name == "check" && a.as_object().unwrap().keys().any(|k| k != "args") {
            return Err(bad("check accepts only args"));
        }
        if matches!(
            name,
            "integer_asset" | "integer_curves" | "integer_outline" | "integer_texture"
        ) {
            if a.as_object().unwrap().len() != 1 {
                return Err(bad("provide only the integer job path"));
            }
            let path = string(&a, "path")?.to_owned();
            return if name == "integer_texture" {
                crate::integer::run(&["texture".to_owned(), path])
            } else if name == "integer_outline" {
                crate::integer::run(&["outline".to_owned(), path])
            } else if name == "integer_curves" {
                crate::integer::run(&["curves".to_owned(), path])
            } else {
                crate::integer::run(&[path])
            };
        }
        if name == "evaluate_pair" {
            if a.as_object().unwrap().len() != 1 {
                return Err(bad("provide only path to the frozen evaluation job"));
            }
            return crate::evaluation::evaluate(string(&a, "path")?.as_ref());
        }
        if name == "check_alignment" {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Request {
                contract: String,
                path: String,
                report: Option<String>,
            }
            let r: Request = serde_json::from_value(a).map_err(bad)?;
            let mut args = vec![r.contract, r.path];
            args.extend(r.report);
            return crate::studio::check_alignment(&args);
        }
        if name == "studio" {
            if a.as_object().unwrap().len() != 1 {
                return Err(bad("studio accepts only commands"));
            }
            return self.studio.run(a["commands"].take());
        }
        if matches!(name, "load" | "new") {
            let path = project_path(&a)?;
            let doc = if name == "new" {
                a["project"].take()
            } else {
                script::document(&path)?
            };
            let (mut scene, inputs) = evaluate(&path, &doc)?;
            let report = inspected(&mut scene, &path)?;
            let p = Project {
                scene,
                inputs,
                path,
                doc: Rc::new(doc),
                marks: BTreeMap::new(),
                history: Vec::new(),
            };
            self.project = Some(p);
            return Ok(report);
        }
        let p = self
            .project
            .as_mut()
            .ok_or_else(|| Error::new("no_session", "load or new first"))?;
        let checked = p.current_source()?;
        match name {
            "save" => {
                let path = if a.get("path").is_some() {
                    project_path(&a)?
                } else {
                    p.path.clone()
                };
                if path.parent() != p.path.parent() {
                    return Err(bad(
                        "save in project directory to retain relative dependencies",
                    ));
                }
                let bytes = serde_json::to_vec_pretty(p.doc.as_ref()).map_err(bad)?;
                std::fs::write(&path, bytes).map_err(|e| Error::file(&path, e))?;
                p.path = path;
                Ok(json!({"path":p.path,"ops":p.doc["ops"].as_array().map_or(0,Vec::len)}))
            }
            "checkpoint" => {
                let key = string(&a, "name")?;
                p.marks.insert(key.to_owned(), p.doc.clone());
                Ok(json!({"name":key}))
            }
            "material_graph" => {
                let id = string(&a, "material")?;
                let m = p
                    .scene
                    .materials
                    .iter()
                    .find(|m| m.id == id)
                    .ok_or_else(|| bad(format!("unknown material {id}")))?;
                Ok(json!({"material":m,"compiled":p.scene.graph.reports.get(id)}))
            }
            "undo" | "topo_edit" | "sculpt_stroke" | "material_edit" | "scene_edit" => {
                let mut candidate = p.doc.clone();
                if name == "undo" && a.get("name").is_some() {
                    candidate = p
                        .marks
                        .get(string(&a, "name")?)
                        .ok_or_else(|| bad("unknown checkpoint"))?
                        .clone();
                } else if name == "undo" && !p.history.is_empty() {
                    candidate = p.history.last().unwrap().clone();
                } else {
                    let candidate = Rc::make_mut(&mut candidate);
                    if name == "material_edit" {
                        let id = string(&a, "material")?;
                        let m = member(&mut candidate["materials"], "id", id)?;
                        let value = a.get("value").ok_or_else(|| bad("missing value"))?;
                        if a.get("node").is_some() {
                            let key = string(&a, "node")?;
                            let n = m
                                .get_mut("graph")
                                .and_then(|g| g.get_mut("nodes"))
                                .and_then(|n| n.get_mut(key))
                                .ok_or_else(|| bad(format!("unknown node {key}")))?;
                            *n = value.clone()
                        } else {
                            m["graph"] = value.clone();
                        }
                    } else if name == "scene_edit" {
                        match string(&a, "scope")? {
                            "instance" => {
                                let inst =
                                    member(&mut candidate["instances"], "id", string(&a, "id")?)?;
                                if let Some(t) = a.get("translate") {
                                    inst["translate"] = t.clone()
                                } else {
                                    let slot = string(&a, "slot")?;
                                    inst["materials"][slot] = json!(string(&a, "material")?);
                                }
                            }
                            scope @ ("part" | "template") => {
                                let list = if scope == "part" {
                                    &mut candidate["parts"]
                                } else {
                                    candidate
                                        .get_mut("templates")
                                        .and_then(|t| t.get_mut(a["template"].as_str()?))
                                        .ok_or_else(|| bad("unknown template"))?
                                };
                                let part = member(list, "part_id", string(&a, "id")?)?;
                                let field = string(&a, "field")?;
                                if !matches!(
                                    field,
                                    "shape" | "translate" | "rotate_deg" | "material"
                                ) {
                                    return Err(bad("invalid part field"));
                                }
                                part[field] =
                                    a.get("value").ok_or_else(|| bad("missing value"))?.clone()
                            }
                            _ => return Err(bad("expected template, instance or part")),
                        }
                    } else {
                        let ops = candidate
                            .as_object_mut()
                            .unwrap()
                            .entry("ops")
                            .or_insert_with(|| json!([]))
                            .as_array_mut()
                            .ok_or_else(|| bad("expected ops array"))?;
                        if name == "undo" {
                            ops.pop().ok_or_else(|| bad("empty history"))?;
                        } else {
                            a["type"] = json!(name);
                            ops.push(a.take())
                        }
                    }
                }
                let (mut scene, inputs) = evaluate(&p.path, &candidate)?;
                let report = inspected(&mut scene, &p.path)?;
                let old = std::mem::replace(&mut p.doc, candidate);
                if name == "undo" {
                    if a.get("name").is_some() {
                        p.history.clear()
                    } else {
                        p.history.pop();
                    }
                } else {
                    p.history.push(old)
                }
                p.scene = scene;
                p.inputs = inputs;
                Ok(report)
            }
            "query_surface" => {
                crate::query::query(&p.scene, serde_json::from_value(a).map_err(bad)?)
            }
            "pick_pixel" | "render" | "inspect" | "check" | "export" | "bake" => {
                let mut args = vec![
                    if name == "pick_pixel" { "render" } else { name }.to_string(),
                    p.path.display().to_string(),
                ];
                if name == "pick_pixel" {
                    args.extend(["-o".into(), "pick.png".into()])
                }
                if let Some(v) = a.get("args") {
                    args.extend(serde_json::from_value::<Vec<String>>(v.clone()).map_err(bad)?)
                }
                let (_, cmd, params, idle) = cli::parse_args(&mut args.into_iter())?;
                if !params.is_empty() {
                    return Err(bad("set parameters in project"));
                }
                if name == "pick_pixel" {
                    let cli::Command::Render(_, opts) = cmd else {
                        unreachable!()
                    };
                    let pixels = serde_json::from_value(a["pixels"].take()).map_err(bad)?;
                    if idle {
                        let mut posed = p.isolated(checked)?;
                        crate::skinning::apply(&mut posed, true)?;
                        return crate::query::pixels(&posed, &opts, pixels);
                    }
                    return crate::query::pixels(&p.scene, &opts, pixels);
                }
                if crate::legacy_check(&cmd) {
                    crate::quality_gate::raw_cages(
                        p.doc.as_object().ok_or_else(|| bad("expected project"))?,
                    )?;
                }
                let isolated = idle
                    || matches!(&cmd,cli::Command::Render(_,opts) if opts.focus.morph.is_some()||opts.motion.is_some())
                    || matches!(cmd, cli::Command::Check { .. });
                if isolated {
                    let scene = p.isolated(checked)?;
                    crate::execute(scene, p.path.clone(), cmd, idle)
                } else {
                    crate::execute_scene(&mut p.scene, p.path.clone(), cmd, false)
                }
            }
            _ => Err(bad("unknown tool")),
        }
    }
}
fn member<'a>(list: &'a mut Value, key: &str, id: &str) -> Result<&'a mut Value> {
    list.as_array_mut()
        .and_then(|v| v.iter_mut().find(|m| m[key] == id))
        .ok_or_else(|| bad(format!("unknown {key} {id}")))
}
fn response(session: &mut Session, line: &str) -> Option<Value> {
    let error = |id: Value, code: i32, message: &str| json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}});
    let _time = crate::perf::span("mcp_request_ns");
    let Ok(mut req) = crate::studio::strict_json(line.as_bytes()) else {
        return Some(error(Value::Null, -32700, "Parse error"));
    };
    if req["jsonrpc"] != "2.0" || !req["method"].is_string() {
        return Some(error(Value::Null, -32600, "Invalid request"));
    }
    let id = req.get_mut("id")?.take();
    let mut params = req
        .get_mut("params")
        .map(Value::take)
        .unwrap_or(Value::Null);
    let p = &mut params;
    let result = match req["method"].as_str().unwrap() {
        "initialize" => {
            json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":crate::MACHINE,"title":crate::PRODUCT,"version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        "tools/list" => catalog(),
        "tools/call" => {
            let a = p
                .get_mut("arguments")
                .map(Value::take)
                .unwrap_or_else(|| json!({}));
            let Some(name) = p["name"].as_str() else {
                return Some(error(id, -32602, "Missing tool name"));
            };

            if !a.is_object() {
                return Some(error(id, -32602, "Expected arguments object"));
            }
            let (failure, v) = match session.dispatch(name, a, p["_meta"].get("mandrel")) {
                Ok(pair) => pair,
                Err(e) => (true, json!({"error":e})),
            };
            if failure {
                crate::compute::discard();
            }
            let content = if session.feedback.structured() {
                if failure {
                    "Tool error".to_owned()
                } else {
                    "See structuredContent".to_owned()
                }
            } else if name == "skills" && v.get("markdown").is_some() {
                crate::guide::SKILL.to_owned()
            } else {
                v.to_string()
            };
            let mut response =
                json!({"isError":failure,"content":[{"type":"text","text":content}]});
            response["structuredContent"] = v;
            response
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    let mut envelope = json!({"jsonrpc":"2.0","id":id});
    envelope["result"] = result;
    Some(envelope)
}
pub fn serve() -> std::process::ExitCode {
    let mut session = Session::default();
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else {
            return std::process::ExitCode::FAILURE;
        };
        if let Some(r) = response(&mut session, &line)
            && writeln!(out, "{r}").and_then(|_| out.flush()).is_err()
        {
            return std::process::ExitCode::FAILURE;
        }
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod performance_tests {
    use super::*;
    #[test]
    fn perf_revisions_match_full_build() {
        let mut session = Session::default();
        let doc = json!({"materials":[{"id":"metal","color":[85,60,95]},{"id":"dark","color":[20,30,40]}],
            "parts":[{"part_id":"a","material":"metal","shape":{"type":"box","size":[1,2,1]}},
            {"part_id":"b","parent":"a","translate":[2,0,0],"material":"metal","shape":{"type":"cylinder","radius":1,"height":2,"segments":16}}]});
        let start = session
            .call("new", json!({"path":"incremental.json","project":doc}))
            .unwrap();
        session.call("checkpoint", json!({"name":"base"})).unwrap();
        for (field, value) in [
            ("material", json!("dark")),
            ("translate", json!([3, 0, 0])),
            ("shape", json!({"type":"box","size":[2,3,1]})),
        ] {
            let command = json!({"scope":"part","id":"a","field":field,"value":value});
            let report = session.call("scene_edit", command).unwrap();
            let p = session.project.as_ref().unwrap();
            let mut full = Scene::from_source(
                source(&p.path, &p.doc).unwrap(),
                &p.path,
                &Default::default(),
            )
            .unwrap();
            assert_eq!(report, inspected(&mut full, &p.path).unwrap());
            assert_eq!(p.scene.fingerprint, full.fingerprint);
            for (i, (a, b)) in p.scene.parts.iter().zip(&full.parts).enumerate() {
                assert_eq!(a.mesh.positions, b.mesh.positions);
                assert_eq!(a.mesh.triangles, b.mesh.triangles);
                assert_eq!(a.world, b.world);
                let tree = crate::contact::query_tree(a);
                let again = crate::contact::query_tree(b);
                assert!(Rc::ptr_eq(&tree, &again));
                let (left, right) = (&p.scene.uv.parts[i], &full.uv.parts[i]);
                assert_eq!(left.len(), right.len());
                for (x, y) in left.iter().zip(right) {
                    assert_eq!((x.uv, x.tangent, x.island), (y.uv, y.tangent, y.island));
                }
            }
        }
        let before = session.project.as_ref().unwrap().doc.clone();
        assert!(session.call("scene_edit",json!({"scope":"part","id":"a","field":"shape","value":{"type":"box","size":[1,0,1]}})).is_err());
        assert!(Rc::ptr_eq(&before, &session.project.as_ref().unwrap().doc));
        assert_eq!(session.call("undo", json!({"name":"base"})).unwrap(), start);
    }
    #[test]
    fn perf_studio_undo_redo() {
        let mut s = crate::studio::Session::default();
        let file = std::env::temp_dir().join(format!(
            "mandrel-native-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let doc = json!({"materials":[{"id":"m","color":[30,50,60]}],"parts":[{"part_id":"plate","material":"m","shape":{"type":"box","size":[1,2,3]}}]});
        std::fs::write(&file, doc.to_string()).unwrap();
        s.run(json!([{"op":"native_open","path":file}])).unwrap();
        let query = json!([{"op":"native_query"}]);
        let first = s.run(query.clone()).unwrap();
        s.run(
            json!([{"op":"native_edit","changes":[{"pointer":"/parts/0/shape/size/0","value":2}]}]),
        )
        .unwrap();
        let second = s.run(query.clone()).unwrap();
        assert_ne!(first, second);
        s.run(json!([{"op":"undo"}])).unwrap();
        assert_eq!(first, s.run(query.clone()).unwrap());
        s.run(json!([{"op":"redo"}])).unwrap();
        assert_eq!(second, s.run(query).unwrap());
        std::fs::remove_file(file).unwrap();
    }
}

#[cfg(test)]
#[test]
fn perf_external_change_blocks_cached_scene() {
    let path = std::env::temp_dir().join(format!(
        "mandrel-dep-{}-{}.rhai",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut session = Session::default();
    let doc = json!({"materials":[{"id":"m","color":[85,60,95]}],"parts":[{"type":"script","path":path}]});
    let script = |n| {
        format!(
            r#"#{{parts:[#{{part_id:"p",material:"m",shape:#{{type:"box",size:[1,1,{n}]}}}}]}}"#
        )
    };
    std::fs::write(&path, script(1)).unwrap();
    session
        .call(
            "new",
            json!({"path":path.with_extension("json"),"project":doc}),
        )
        .unwrap();
    std::fs::write(&path, script(2)).unwrap();
    assert_eq!(
        session.call("inspect", json!({})).unwrap_err().code,
        "changed_dependency"
    );
    std::fs::remove_file(path).unwrap();
}

#[cfg(test)]
mod embedded_guide_tests {
    use super::*;

    #[test]
    fn embedded_guide_matches_cli_and_both_transports() {
        let mut session = Session::default();
        let result = response(
            &mut session,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"skills","arguments":{}}}"#,
        ).unwrap();
        let reply = &result["result"];
        assert_eq!(reply["isError"], false);
        assert_eq!(reply["structuredContent"]["markdown"], crate::guide::SKILL);
        assert_eq!(reply["content"][0]["text"], crate::guide::SKILL);
        let list = catalog();
        for tool in list["tools"].as_array().unwrap() {
            let detail = session
                .call("skills", json!({"operation":tool["name"]}))
                .unwrap();
            assert_eq!(detail, *tool);
        }
    }

    #[test]
    fn parser_preserves_lazy_errors_and_batch_options() {
        let mut first = std::iter::once("bad".to_owned())
            .chain(std::iter::from_fn(|| panic!("read past invalid command")));
        let err = cli::parse_args(&mut first).err().unwrap();
        assert_eq!(err.code, "invalid_arguments");
        assert_eq!(
            err.message,
            format!("unknown command 'bad'\n{}", crate::guide::HELP)
        );
        let args = [
            "render",
            "a.json",
            "--view",
            "front",
            "--size",
            "256",
            "-o",
            "frame.png",
        ]
        .map(String::from);
        let (path, command, params, idle) = cli::parse_args(&mut args.into_iter()).unwrap();
        assert_eq!(path, PathBuf::from("a.json"));
        assert!(params.is_empty() && !idle);
        let cli::Command::Render(dest, opts) = command else {
            panic!("render expected")
        };
        assert_eq!(dest, PathBuf::from("frame.png"));
        assert!(opts.view == cli::View::Front);
        assert_eq!(opts.size, 256);
    }
}
