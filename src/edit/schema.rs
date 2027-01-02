//! Shared discovery for the two native project-log tools.
use serde_json::{Value, json};

fn array(items: Value, len: usize) -> Value {
    json!({"type":"array","items":items,"minItems":len,"maxItems":len})
}
fn vector() -> Value {
    array(json!({"type":"number"}), 3)
}
fn index() -> Value {
    json!({"type":"integer","minimum":0})
}
fn edges() -> Value {
    json!({"type":"array","minItems":1,"items":array(index(),2)})
}
fn weight() -> Value {
    json!({"type":"number","minimum":0,"maximum":1})
}
fn levels() -> Value {
    json!({"type":"integer","minimum":1,"maximum":5})
}
fn positive() -> Value {
    json!({"type":"number","exclusiveMinimum":0,"description":"metres"})
}
fn selector() -> Value {
    json!({"type":"object","additionalProperties":false,"description":"Intersection of face predicates. Empty object selects all. Spatial tests use world face centroids; vertices and edges select incident faces.","properties":{
        "vertices":{"type":"array","items":index()},"edges":edges(),"faces":{"type":"array","items":index()},
        "tag":index(),"connected":{"type":"integer","minimum":0,"description":"seed face of an edge-connected component"},
        "bounds":array(vector(),2),
        "sphere":{"type":"array","minItems":2,"maxItems":2,"prefixItems":[vector(),positive()]},
        "cone":{"type":"array","minItems":2,"maxItems":2,"prefixItems":[vector(),{"type":"number","minimum":0,"maximum":180}]}
    }})
}
fn sculpt() -> Value {
    let weights = json!({"type":"array","items":weight(),"minItems":2,"maxItems":256});
    let props = json!({
        "part_id":{"type":"string"},
        "brush":{"type":"string","enum":["draw","clay","inflate","deflate","smooth","grab","pinch","flatten","scrape","crease","carve","elastic","twist","noise","mask"]},
        "path":{"type":"array","minItems":1,"maxItems":65536,"items":vector(),"description":"World positions (m); Catmull-Rom projection, <=65536 samples including copies"},
        "radius":positive(),
        "strength":{"type":"number","not":{"const":0},"description":"Twist degrees; grab, elastic, smooth, pinch, flatten, scrape and mask dimensionless; otherwise metres. |mask/flatten/scrape| <= 1. Negative mask erases."},
        "delta":vector(),"direction":vector(),"plane_offset":{"type":"number","description":"Signed flatten/scrape plane offset (m)"},
        "pressure":{"oneOf":[weight(),{"type":"array","minItems":1,"items":weight()}],"default":1,"description":"Uniform or one weight per input point"},
        "falloff":{"oneOf":[{"enum":["smooth","linear","sharp","constant"]},weights],"description":"Profile name or uniformly spaced center-to-edge weights"},
        "texture":{"type":"array","items":weights,"minItems":2,"maxItems":256,"description":"Rectangular brush-local weight grid, bilinear"},
        "symmetry":{"type":"array","items":{"enum":["x","y","z"]},"uniqueItems":true,"maxItems":3},
        "center":vector(),"radial":{"type":"object","additionalProperties":false,"required":["axis","count"],"properties":{"axis":vector(),"count":{"type":"integer","minimum":2,"maximum":64}}},
        "seed":{"type":"integer","minimum":0,"maximum":u64::MAX,"default":0},"select":selector(),
        "refine":{"type":"boolean","default":false},"levels":levels(),"edge_length":positive(),"curvature":weight()
    });
    json!({"type":"object","properties":props,"additionalProperties":false,"required":["part_id","brush","path","radius","strength"],
    "allOf":[
        {"if":{"properties":{"brush":{"enum":["grab","elastic"]}}},"then":{"required":["delta"]},"else":{"not":{"required":["delta"]}}},
        {"if":{"required":["seed"]},"then":{"properties":{"brush":{"const":"noise"}}}},
        {"if":{"required":["plane_offset"]},"then":{"properties":{"brush":{"enum":["flatten","scrape"]}}}},
        {"if":{"properties":{"brush":{"enum":["flatten","scrape","mask"]}}},"then":{"properties":{"strength":{"minimum":-1,"maximum":1}}}},
        {"if":{"required":["refine"],"properties":{"refine":{"const":true}}},"then":{"not":{"required":["levels"]}},"else":{"if":{"required":["edge_length"]},"then":{"required":["levels"]}}},
        {"if":{"required":["curvature"]},"then":{"required":["edge_length"]}}
    ]})
}
fn topology() -> Value {
    let mut props = json!({
        "part_id":{"type":"string"},"operator":{"type":"string"},"select":selector(),"factor":weight(),"distance":{"type":"number","not":{"const":0}},"direction":vector(),
        "edges":edges(),"width":positive(),"normal":vector(),"offset":{"type":"number"},"loops":array(json!({"type":"array","minItems":3,"items":index()}),2),
        "weight":weight(),"levels":levels(),"edge_length":positive(),"curvature":weight(),
        "iterations":{"type":"integer","minimum":1,"maximum":32},"feature_angle_deg":{"type":"number","exclusiveMinimum":0,"maximum":180,"default":45},
        "count":{"type":"integer","minimum":1},"max_error":positive()
    });
    let ops = [
        ("inset_faces", "select factor", ""),
        ("extrude_faces", "select distance", "direction"),
        ("bevel_edges", "edges width", ""),
        ("loop_cut", "normal offset", ""),
        ("bridge_loops", "loops", ""),
        ("set_crease", "edges weight levels", ""),
        ("split_edges", "edges", "factor"),
        ("subdivide", "select levels", "edge_length curvature"),
        ("quadrangulate", "select", ""),
        ("smooth", "select factor iterations", "feature_angle_deg"),
        ("relax", "select factor iterations", "feature_angle_deg"),
        (
            "remesh",
            "select levels edge_length",
            "curvature feature_angle_deg",
        ),
        ("decimate", "select count max_error", "feature_angle_deg"),
    ];
    props["operator"]["enum"] = json!(ops.map(|(name, _, _)| name));
    let cases=ops.map(|(name,required,optional)| {
        let mut fields=json!({"operator":{"const":name},"part_id":{}});
        for key in required.split_whitespace().chain(optional.split_whitespace()) {fields[key]=json!({});}
        if name=="set_crease" {fields["levels"]=json!({"maximum":4});}
        if matches!(name,"inset_faces"|"split_edges") {fields["factor"]=json!({"exclusiveMinimum":0,"exclusiveMaximum":1});}
        if matches!(name,"smooth"|"relax") {fields["factor"]=json!({"exclusiveMinimum":0});}
        json!({"properties":fields,"required":required.split_whitespace().collect::<Vec<_>>(),"additionalProperties":false})
    });
    json!({"type":"object","required":["operator","part_id"],"properties":props,"oneOf":cases,"additionalProperties":false,"dependentRequired":{"curvature":["edge_length"]}})
}

pub(crate) fn mcp_tool(name: &str) -> Option<Value> {
    let (description, schema) = match name {
        "sculpt_stroke" => (
            "Append a world-space sculpt stroke in metres. Optional pressure, texture, painted masks, mirrored/radial copies and local refinement. Use delta for grab/elastic. See inspect parts[].edit_metrics.",
            sculpt(),
        ),
        "topo_edit" => (
            "Append a native closed-mesh edit. Select incident faces or a connected component. Local subdivision transfers UV corners and masks. Decimation protects seams and enforces max_error in metres. Inspect edit_metrics.",
            topology(),
        ),
        _ => return None,
    };
    Some(json!({"name":name,"description":description,"inputSchema":schema}))
}
