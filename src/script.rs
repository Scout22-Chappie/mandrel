//! Pure, bounded scene expansion before parameter binding.
use crate::error::{Error, Result};
use crate::{
    fixed::{Matrix3, ONE, V3 as V, ZERO, q},
    script_numeric as numeric,
};
use rhai::{Array, Dynamic, Engine, EvalAltResult, NativeCallContext};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::BTreeMap, path::Path, rc::Rc};

type Lines = BTreeMap<String, String>;
fn bad(e: impl std::fmt::Display) -> Error {
    Error::new("invalid_script", e.to_string())
}
fn vec3(a: Array) -> std::result::Result<V, Box<EvalAltResult>> {
    if a.len() != 3 {
        return Err("expected vec3".into());
    }
    let n = |i: usize| numeric::number(&a[i]);
    Ok(V::new(n(0)?, n(1)?, n(2)?))
}
fn array(v: V) -> Array {
    v.to_array().map(Dynamic::from).into()
}
type Emitted = Vec<(&'static str, rhai::Position, rhai::Map)>;
fn execute(code: &str, name: &str) -> Result<(Dynamic, Emitted)> {
    let mut e = Engine::new();
    numeric::register(&mut e);
    e.on_print(|s| eprintln!("{s}"))
        .on_debug(|s, _, at| eprintln!("{at}: {s}"));
    e.set_max_operations(2_000_000)
        .set_max_expr_depths(48, 32)
        .set_max_call_levels(48)
        .set_max_array_size(262144)
        .set_max_map_size(4096)
        .set_max_string_size(1048576);
    for sym in ["eval", "print", "debug", "hash", "import", "export"] {
        e.disable_symbol(sym);
    }
    e.register_fn("noise", |seed: i64, x: i64| {
        let mut u = (seed as u64) ^ (x as u64).wrapping_mul(0x9e3779b97f4a7c15);
        u = (u ^ (u >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        u = (u ^ (u >> 27)).wrapping_mul(0x94d049bb133111eb);
        q((u ^ (u >> 31)) >> 11) / q(1u64 << 53)
    });
    e.register_fn(
        "dot",
        |a: Array, b: Array| -> std::result::Result<_, Box<EvalAltResult>> {
            Ok(vec3(a)?.dot(vec3(b)?))
        },
    );
    e.register_fn(
        "cross",
        |a: Array, b: Array| -> std::result::Result<_, Box<EvalAltResult>> {
            Ok(array(vec3(a)?.cross(vec3(b)?)))
        },
    );
    e.register_fn(
        "transform",
        |m: Array, p: Array| -> std::result::Result<_, Box<EvalAltResult>> {
            if m.len() != 16 {
                return Err("expected 16 matrix entries".into());
            }
            let mut cols = [ZERO; 16];
            for (n, v) in cols.iter_mut().zip(&m) {
                *n = numeric::number(v)?;
            }
            let [x, y, z, t] =
                std::array::from_fn(|i| V::new(cols[4 * i], cols[4 * i + 1], cols[4 * i + 2]));
            Ok(array(Matrix3([x, y, z]) * vec3(p)? + t))
        },
    );
    e.register_fn(
        "bezier",
        |a: Array,
         b: Array,
         c: Array,
         d: Array,
         t: Dynamic|
         -> std::result::Result<_, Box<EvalAltResult>> {
            let t = numeric::number(&t)?;
            let s = ONE - t;
            Ok(array(
                vec3(a)? * s * s * s
                    + q(3) * s * t * (s * vec3(b)? + t * vec3(c)?)
                    + vec3(d)? * t * t * t,
            ))
        },
    );
    let emitted = Rc::new(RefCell::new(Vec::new()));
    for (fun, key) in [("part", "parts"), ("op", "ops")] {
        let out = emitted.clone();
        e.register_fn(
            fun,
            move |ctx: NativeCallContext,
                  m: rhai::Map|
                  -> std::result::Result<(), Box<EvalAltResult>> {
                let mut v = out.borrow_mut();
                if v.len() >= 16384 {
                    return Err("emission limit".into());
                }
                v.push((key, ctx.call_position(), m));
                Ok(())
            },
        );
    }
    let result = e.eval::<Dynamic>(&numeric::literals(code)).map_err(|err| {
        bad(format!("{name}: {err}"))
            .details(json!({"line":err.position().line(),"column":err.position().position()}))
    })?;
    Ok((result, emitted.take()))
}
fn eval(code: &str, name: &str, lines: &mut Lines) -> Result<Value> {
    let (result, emitted) = execute(code, name)?;
    let mut root = if result.is_unit() {
        json!({})
    } else {
        numeric::value(result).map_err(bad)?
    };
    if root.is_array() {
        root = json!({"parts":root})
    }
    if !root.is_object() {
        return Err(bad("expected a scene or array of parts"));
    }
    for (key, pos, m) in emitted {
        let item = numeric::value(Dynamic::from(m)).map_err(bad)?;
        if let Some(id) = item["part_id"].as_str() {
            lines.insert(id.into(), format!("{name} {pos}"));
        }
        append(&mut root, key, item)?;
    }
    Ok(root)
}
fn append(root: &mut Value, key: &str, item: Value) -> Result<()> {
    root.as_object_mut()
        .unwrap()
        .entry(key)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| bad(format!("expected array for {key}")))?
        .push(item);
    Ok(())
}
pub fn read(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| Error::file(path, e))
}
pub fn document(path: &Path) -> Result<Value> {
    crate::storage::project_input(
        serde_json::from_slice(&read(path)?)
            .map_err(|e| Error::new("invalid_spec", e.to_string()))?,
    )
}
pub struct Source {
    pub root: Value,
    pub external: bool,
    pub fingerprint: u64,
    pub deps: u64,
    pub lines: Lines,
}
fn resolve(v: &mut Value, base: &Path, deps: &mut u64) -> Result<()> {
    match v {
        Value::Array(a) => {
            for child in a {
                resolve(child, base, deps)?
            }
        }
        Value::Object(m) => {
            let field = match m.get("type").and_then(Value::as_str) {
                Some("heightfield") => "image",
                Some("import") => "path",
                _ if m.get("op").is_some_and(|x| x == "image") => "path",
                _ => "",
            };
            if !field.is_empty()
                && let Some(Value::String(s)) = m.get_mut(field)
            {
                let p = base.join(&*s);
                *deps = deps.rotate_left(7) ^ crate::material::fingerprint(&read(&p)?);
                *s = p.to_str().ok_or_else(|| bad("non UTF-8 path"))?.into();
            }
            for child in m.values_mut() {
                resolve(child, base, deps)?
            }
        }
        _ => {}
    }
    Ok(())
}
pub fn source(path: &Path) -> Result<Source> {
    expand(path, read(path)?)
}
pub fn expand(path: &Path, data: Vec<u8>) -> Result<Source> {
    let _perf = crate::perf::span("parse_ns");
    let mut lines = Lines::new();
    let base = path.parent().unwrap();
    let mut v = if path.extension().is_some_and(|v| v == "rhai") {
        eval(
            std::str::from_utf8(&data).map_err(bad)?,
            &path.display().to_string(),
            &mut lines,
        )?
    } else {
        crate::storage::project_input(
            serde_json::from_slice(&data).map_err(|e| Error::new("invalid_spec", e.to_string()))?,
        )?
    };
    let mut changed = path.extension().is_some_and(|v| v == "rhai");
    for key in ["parts", "ops"] {
        if !v[key]
            .as_array()
            .is_some_and(|a| a.iter().any(|item| item["type"] == "script"))
        {
            continue;
        }
        let items = std::mem::take(v[key].as_array_mut().unwrap());
        for item in items {
            if item["type"] != "script" {
                append(&mut v, key, item)?;
                continue;
            }
            if item.as_object().unwrap().len() != 2 {
                return Err(bad("script requires only type and one of path/code"));
            }
            changed = true;
            let mut out = match (item["path"].as_str(), item["code"].as_str()) {
                (Some(f), None) => eval(
                    std::str::from_utf8(&read(&base.join(f))?).map_err(bad)?,
                    f,
                    &mut lines,
                )?,
                (None, Some(s)) => eval(s, "inline", &mut lines)?,
                _ => return Err(bad("script requires exactly one path or code")),
            };
            for (k, x) in out.as_object_mut().unwrap() {
                if let Some(list) = x.as_array_mut() {
                    for el in list.drain(..) {
                        append(&mut v, k, el)?
                    }
                } else if v.get(k).is_none() {
                    v[k] = x.take()
                } else {
                    return Err(bad(format!("duplicate field {k}")));
                }
            }
        }
    }
    let mut deps = 0;
    let external = changed || contains_asset(&v);
    let hybrid = external || v.get("ops").is_some();
    let fingerprint = if hybrid {
        let hash = crate::material::fingerprint(&serde_json::to_vec(&v).map_err(bad)?);
        resolve(&mut v, base, &mut deps)?;
        hash
    } else {
        crate::material::fingerprint(&data)
    };
    Ok(Source {
        external,
        root: v,
        fingerprint,
        deps,
        lines,
    })
}
fn contains_asset(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.iter().any(contains_asset),
        Value::Object(m) => {
            matches!(
                m.get("type").and_then(Value::as_str),
                Some("import" | "heightfield")
            ) || m.get("op").is_some_and(|x| x == "image")
                || m.values().any(contains_asset)
        }
        _ => false,
    }
}

// A source sample is authored as a bounded Rhai program, with no image
// loader or file access inside the sandbox. Quantize only at the PNG boundary.
pub fn swatch(input: &Path, output: &Path) -> Result<Value> {
    let (value, emitted) = execute(
        std::str::from_utf8(&read(input)?).map_err(bad)?,
        &input.display().to_string(),
    )?;
    let mut fields = value
        .try_cast::<rhai::Map>()
        .ok_or_else(|| bad("expected swatch object"))?;
    let mut dimension = |key: &str| -> Result<u32> {
        let n = fields
            .remove(key)
            .and_then(|v| v.try_cast::<i64>())
            .ok_or_else(|| bad(format!("expected integer {key}")))?;
        u32::try_from(n).map_err(bad)
    };
    let width = dimension("width")?;
    let height = dimension("height")?;
    let linear = fields
        .remove("linear")
        .and_then(|v| v.try_cast::<Array>())
        .ok_or_else(|| bad("expected linear RGB array"))?;
    if !fields.is_empty() || !emitted.is_empty() {
        return Err(bad("unexpected swatch fields or geometry"));
    }
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) != linear.len() as u64 {
        return Err(bad("swatch requires width*height RGB samples"));
    }
    let mut raw = Vec::with_capacity(6 * linear.len());
    for (i, c) in linear.into_iter().enumerate() {
        let c = c
            .try_cast::<Array>()
            .filter(|v| v.len() == 3)
            .ok_or_else(|| bad(format!("expected RGB triple at {i}")))?;
        for component in &c {
            let x = numeric::number(component).map_err(bad)?;
            if !(ZERO..=ONE).contains(&x) {
                return Err(bad(format!("linear sample {i} outside [0,1]")));
            }
            let code = (crate::sample::encode_srgb(x) * q(65535)).round().int() as u16;
            raw.extend_from_slice(&code.to_be_bytes());
        }
    }
    let mut bytes = Vec::new();
    let mut enc = png::Encoder::new(&mut bytes, width, height);
    enc.set_depth(png::BitDepth::Sixteen);
    enc.set_color(png::ColorType::Rgb);
    enc.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut writer = enc.write_header().map_err(bad)?;
    writer.write_image_data(&raw).map_err(bad)?;
    writer.finish().map_err(bad)?;
    std::fs::write(output, &bytes).map_err(|e| Error::file(output, e))?;
    Ok(
        json!({"width":width,"height":height,"depth":16,"color_space":"sRGB","fingerprint":format!("{:016x}",crate::material::fingerprint(&bytes))}),
    )
}

#[cfg(test)]
mod numeric_tests {
    use super::*;
    use crate::fixed::Q;
    #[test]
    fn exact_script_arithmetic_and_scene_emission() {
        let code = r#"
        // 0.25 and 2e8 here are comment text.
        let x=9007199254740993.125 - 9007199254740992.125;
        let v=bezier([0,0,0],[1,2,3],[2,4,6],[3,6,9],0.5);
        let steps=[];
        for i in 0..3{steps.push(i.to_fixed()*0.25);}
        part(#{part_id:"p.123",material:"red",shape:#{type:"box",size:[x,2,3]}});
        #{label:"1.25e6",value:x,points:v,steps:steps,unit:1.25e-2*80,
          transformed:transform([1,0,0,0,0,1,0,0,0,0,1,0,2,3,4,1],[0,1,2]),
          cross:cross([1,0,0],[0,1,0]),dot:dot([0,0,2],[0,0,3])}
        "#;
        let mut lines = Lines::new();
        let v = eval(code, "analytic", &mut lines).unwrap();
        assert_eq!(v["value"], 1);
        assert_eq!(v["label"], "1.25e6");
        assert_eq!(v["parts"][0]["part_id"], "p.123");
        assert!(lines.contains_key("p.123"));
        let unit: Q = serde_json::from_value(v["unit"].clone()).unwrap();
        assert!((unit - ONE).abs() <= q(40) * Q::ULP);
        assert_eq!(v["transformed"], json!([2, 4, 6]));
        assert_eq!(v["cross"], json!([0, 0, 1]));
        assert_eq!(v["dot"], 6);
        let points: [Q; 3] = serde_json::from_value(v["points"].clone()).unwrap();
        assert_eq!(points, [q(3) / q(2), q(3), q(9) / q(2)]);
        let steps: [Q; 3] = serde_json::from_value(v["steps"].clone()).unwrap();
        assert_eq!(steps, [ZERO, ONE / q(4), ONE / q(2)]);
    }
    #[test]
    fn numeric_errors_do_not_produce_geometry() {
        for code in [
            "#{v:1.0/0}",
            "#{v:1e-50}",
            "#{v:1e50}",
            "#{v:sqrt(-1.0)}",
            "#{v:fixed(\"abc\")}",
        ] {
            assert!(eval(code, "domain", &mut Lines::new()).is_err(), "{code}");
        }
    }
}
