//! Build-time projection of Studio's serde input types. No Rust source or
//! compiler is needed by discoverability clients at runtime.
use build_json::{Value, json};
use std::{collections::BTreeMap, env, fs, path::PathBuf};
use syn::{Attribute, Expr, Fields, GenericArgument, Item, Lit, Meta, PathArguments, Type};

type Types = BTreeMap<(String, String), Item>;

fn attr(attrs: &[Attribute], key: &str) -> Option<String> {
    for a in attrs.iter().filter(|a| a.path().is_ident("serde")) {
        let args = a
            .parse_args_with(syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated)
            .unwrap();
        for arg in args {
            if arg.path().is_ident(key) {
                return Some(match arg {
                    Meta::NameValue(pair) => match pair.value {
                        Expr::Lit(syn::ExprLit {
                            lit: Lit::Str(s), ..
                        }) => s.value(),
                        _ => unreachable!(),
                    },
                    _ => String::new(),
                });
            }
        }
    }
    None
}

fn named(s: &str, attrs: &[Attribute], case: &str) -> String {
    attr(attrs, "rename").unwrap_or_else(|| match case {
        "snake_case" => {
            let mut out = String::new();
            for ch in s.chars() {
                if !out.is_empty() && ch.is_ascii_uppercase() {
                    out.push('_');
                }
                out.push(ch.to_ascii_lowercase());
            }
            out
        }
        "lowercase" => s.to_lowercase(),
        _ => s.into(),
    })
}

fn fields(types: &Types, module: &str, fields: &Fields, depth: usize) -> Value {
    if let Fields::Unnamed(f) = fields {
        return schema(types, module, &f.unnamed[0].ty, depth);
    }
    let mut props = json!({});
    let mut required = Vec::new();
    let mut open = false;
    for field in fields {
        if attr(&field.attrs, "skip").is_some() {
            continue;
        }
        if attr(&field.attrs, "flatten").is_some() {
            open = true;
            continue;
        }
        let key = named(&field.ident.as_ref().unwrap().to_string(), &field.attrs, "");
        let mut ty = schema(types, module, &field.ty, depth);
        let optional =
            matches!(&field.ty,Type::Path(p) if p.path.segments.last().unwrap().ident=="Option");
        match attr(&field.attrs, "default") {
            None if !optional => required.push(key.clone()),
            Some(s) if s.is_empty() && !optional => match ty["type"].as_str() {
                Some("boolean") => ty["default"] = json!(false),
                Some("integer" | "number") => ty["default"] = json!(0),
                Some("array") => ty["default"] = json!([]),
                _ => (),
            },
            _ => (),
        }
        let unit = match key.as_str() {
            "degrees_per_mm" => Some("deg/mm"),
            "px_per_mm" => Some("px/mm"),
            "degrees" => Some("deg"),
            "uv" | "barycentric" | "weights" | "factors" | "factor" => Some("dimensionless"),
            "size" if module == "clay" || module == "selector" => Some("px"),
            _ => key.rsplit_once('_').map(|(_, suffix)| suffix).filter(|s| {
                matches!(
                    *s,
                    "mm" | "mm2" | "mm3" | "m" | "px" | "deg" | "s" | "bytes"
                )
            }),
        };
        if let Some(unit) = unit {
            ty["unit"] = json!(unit);
        }
        if module == "deform" && key == "falloff" {
            ty["minItems"] = json!(2);
            ty["items"] = json!({"type":"array","minItems":2,"maxItems":2,"prefixItems":[
                {"type":"number","unit":"mm","minimum":0},
                {"type":"number","unit":"dimensionless","minimum":0,"maximum":1}]});
            ty["description"] = json!("Start at radius zero, then use strictly increasing radii.");
        }
        if matches!(module, "deform" | "studio" | "overview") && key == "space" {
            ty["enum"] = json!(["world", "local", "camera"]);
            if optional {
                ty["default"] = json!("world");
            }
        }
        if module == "asset" && key == "delta" {
            ty["description"] = json!(
                "Morph delta in asset-local metres for POSITION; dimensionless for NORMAL and TANGENT."
            );
        }
        if module == "studio"
            && matches!(key.as_str(), "world_mm" | "weights" | "faces")
            && ty["type"] == "object"
        {
            ty["propertyNames"] = json!({"pattern":"^(0|[1-9][0-9]*)$"});
            if key == "weights" {
                ty["additionalProperties"] = json!({"type":"number","minimum":0,"maximum":1});
            }
        }
        props[key] = ty;
    }
    json!({"type":"object","properties":props,"required":required,"additionalProperties":open})
}

fn variants(
    types: &Types,
    module: &str,
    item: &syn::ItemEnum,
    depth: usize,
) -> Vec<(String, Value)> {
    let tag = attr(&item.attrs, "tag");
    let case = attr(&item.attrs, "rename_all").unwrap_or_default();
    item.variants
        .iter()
        .map(|v| {
            let name = named(&v.ident.to_string(), &v.attrs, &case);
            let mut obj = fields(types, module, &v.fields, depth);
            if let Some(key) = &tag {
                obj["properties"][key] = json!({"const":name});
                if obj["required"].is_null() {
                    obj["required"] = json!([]);
                }
                obj["required"].as_array_mut().unwrap().push(json!(key));
            } else if matches!(v.fields, Fields::Unit) {
                obj = json!({"const":name});
            }
            (name, obj)
        })
        .collect()
}

fn schema(types: &Types, module: &str, ty: &Type, depth: usize) -> Value {
    match ty {
        Type::Array(a) => {
            let mut obj = json!({"type":"array","items":schema(types,module,&a.elem,depth)});
            if let Expr::Lit(syn::ExprLit {
                lit: Lit::Int(n), ..
            }) = &a.len
            {
                let n: usize = n.base10_parse().unwrap();
                obj["minItems"] = json!(n);
                obj["maxItems"] = json!(n);
            }
            obj
        }
        Type::Tuple(t) => {
            json!({"type":"array","prefixItems":t.elems.iter().map(|ty|schema(types,module,ty,depth)).collect::<Vec<_>>(),"minItems":t.elems.len(),"maxItems":t.elems.len()})
        }
        Type::Path(p) => {
            let mut path = p.path.segments.iter().rev();
            let last = path.next().unwrap();
            let name = last.ident.to_string();
            let inner = || {
                let PathArguments::AngleBracketed(args) = &last.arguments else {
                    unreachable!()
                };
                let GenericArgument::Type(t) = args.args.last().unwrap() else {
                    unreachable!()
                };
                schema(types, module, t, depth)
            };
            match name.as_str() {
                "String" => json!({"type":"string"}),
                "PathBuf" => {
                    json!({"type":"string","description":"File or directory path relative to the process working directory unless absolute."})
                }
                "Self" if module == "selector" => json!({"$ref":"#/properties/expr"}),
                "bool" => json!({"type":"boolean"}),
                "Q" | "Number" => json!({"type":"number"}),
                "V2" | "V3" | "V4" => {
                    let n = name[1..].parse::<usize>().unwrap();
                    json!({"type":"array","items":{"type":"number"},"minItems":n,"maxItems":n})
                }
                "u8" => json!({"type":"integer","minimum":0,"maximum":u8::MAX}),
                "u16" => json!({"type":"integer","minimum":0,"maximum":u16::MAX}),
                "u32" => json!({"type":"integer","minimum":0,"maximum":u32::MAX}),
                "usize" | "u64" | "u128" => json!({"type":"integer","minimum":0}),
                "i32" | "i64" | "isize" => json!({"type":"integer"}),
                "Box" | "Arc" | "Option" => inner(),
                "Vec" | "BTreeSet" => json!({"type":"array","items":inner()}),
                "BTreeMap" => json!({"type":"object","additionalProperties":inner()}),
                "Value" => json!({}),
                _ => {
                    let mut scope = path
                        .next()
                        .map_or_else(|| module.to_owned(), |s| s.ident.to_string());
                    if scope == "glb" {
                        scope = match name.as_str() {
                            "Edit" => "operations",
                            "Pose" | "Collision" => "pose",
                            "Rebuild" => "rebuild",
                            _ => "glb",
                        }
                        .into();
                    }
                    let found = types.get_key_value(&(scope, name.clone())).or_else(|| {
                        let mut rows = types.iter().filter(|((_, n), _)| *n == name);
                        let one = rows.next()?;
                        rows.next().is_none().then_some(one)
                    });
                    match found.filter(|_| depth < 5) {
                        Some(((m, _), Item::Struct(s))) => {
                            let mut obj = fields(types, m, &s.fields, depth + 1);
                            if attr(&s.attrs, "default").is_some() {
                                obj["required"] = json!([]);
                            }
                            obj
                        }
                        Some(((m, _), Item::Enum(e))) => {
                            json!({"oneOf":variants(types,m,e,depth+1).into_iter().map(|(_,v)|v).collect::<Vec<_>>()})
                        }
                        _ => json!({"title":name}),
                    }
                }
            }
        }
        _ => json!({}),
    }
}

fn main() {
    let mut types = Types::new();
    let mut files = vec![
        PathBuf::from("src/studio.rs"),
        "src/studio/fillet/protocol.rs".into(),
        "src/adapter.rs".into(),
        "src/fit.rs".into(),
        "src/storage.rs".into(),
    ];
    for dir in ["src/studio", "src/studio/glb"] {
        println!("cargo:rerun-if-changed={dir}");
        files.extend(
            fs::read_dir(dir)
                .unwrap()
                .map(|f| f.unwrap().path())
                .filter(|p| p.extension().is_some_and(|e| e == "rs")),
        );
    }
    for file in files {
        println!("cargo:rerun-if-changed={}", file.display());
        let module = file.file_stem().unwrap().to_str().unwrap();
        for item in syn::parse_file(&fs::read_to_string(&file).unwrap())
            .unwrap()
            .items
        {
            let id = match &item {
                Item::Enum(e) => &e.ident,
                Item::Struct(s) => &s.ident,
                _ => continue,
            };
            types.insert((module.to_owned(), id.to_string()), item);
        }
    }
    let mut result =
        String::from("fn generated_schema(name:&str) -> Option<&'static str> { match name {\n");
    let mut names = std::collections::BTreeSet::new();
    for ((module, _), item) in &types {
        if let Item::Enum(e) = item
            && attr(&e.attrs, "tag").as_deref() == Some("op")
        {
            for (name, value) in variants(&types, module, e, 0) {
                assert!(
                    names.insert(name.clone()),
                    "duplicate Studio operation {name}"
                );
                result.push_str(&format!("{name:?} => Some({:?}),\n", value.to_string()));
            }
        }
    }
    result.push_str("_=>None, }}\n");
    result.push_str(&format!(
        "pub(super) const NAMES: &[&str]=&{:?};",
        names.into_iter().collect::<Vec<_>>()
    ));
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("studio_schema.rs"),
        result,
    )
    .unwrap();
}
