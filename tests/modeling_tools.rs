//! Original indexed surfaces. Verify the public Studio contract and the actual
//! active rows written to the MGB, independently of the editor's row decoder.
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn fixed(n: i32) -> [u8; 32] {
    let mut b = [0; 32];
    b[16..].copy_from_slice(&i128::from(n).to_le_bytes());
    b
}
fn fixture(name: &str, points: &[[i32; 3]], faces: &[[u32; 3]], attributed: bool) -> PathBuf {
    let dir = PathBuf::from(format!("target/modeling-{name}-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut views = vec![];
    let mut accessors = vec![];
    let mut bin = vec![];
    let mut add = |data: Vec<u8>, kind: u32, layout: &str, count: usize| {
        let id = views.len();
        views.push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":data.len()}));
        accessors.push(json!({"bufferView":id,"count":count,"componentType":kind,"type":layout}));
        bin.extend(data);
    };
    let real = 0x4d51;
    let count = points.len();
    add(
        points.iter().flatten().copied().flat_map(fixed).collect(),
        real,
        "VEC3",
        count,
    );
    add(
        faces
            .iter()
            .flatten()
            .copied()
            .flat_map(u32::to_le_bytes)
            .collect(),
        5125,
        "SCALAR",
        faces.len() * 3,
    );
    let mut prim = json!({"indices":1,"attributes":{"POSITION":0}});
    let mut nodes = json!([{"mesh":0},{"mesh":0}]);
    if attributed {
        let uv = points
            .iter()
            .enumerate()
            .flat_map(|(i, p)| [p[0] + if i >= 3 { 2 } else { 0 }, p[1]]);
        add(uv.flat_map(fixed).collect(), real, "VEC2", count);
        add(
            (0..count).flat_map(|_| [0, 0, 1]).flat_map(fixed).collect(),
            real,
            "VEC3",
            count,
        );
        add(
            (0..count)
                .flat_map(|_| [1, 0, 0, 1])
                .flat_map(fixed)
                .collect(),
            real,
            "VEC4",
            count,
        );
        let bone = |i| u8::from(i == 2 || i == 4);
        add(
            (0..count).flat_map(|i| [bone(i), 0, 0, 0]).collect(),
            5121,
            "VEC4",
            count,
        );
        add([255, 0, 0, 0].repeat(count), 5121, "VEC4", count);
        add(
            (0..count)
                .flat_map(|i| [0, 0, i32::from(bone(i))])
                .flat_map(fixed)
                .collect(),
            real,
            "VEC3",
            count,
        );
        add(
            (0..count)
                .flat_map(|i| [i as u8 + 1, 32, 64, 255])
                .collect(),
            5121,
            "VEC4",
            count,
        );
        prim = json!({"indices":1,"attributes":{"POSITION":0,"TEXCOORD_0":2,"NORMAL":3,"TANGENT":4,"JOINTS_0":5,"WEIGHTS_0":6,"_LABEL":8},"targets":[{"POSITION":7}]});
        nodes = json!([{"mesh":0,"skin":0},{"mesh":0,"skin":0},{},{}]);
        accessors[6]["normalized"] = json!(true);
        accessors[7]["min"] = json!([0, 0, 0]);
        accessors[7]["max"] = json!([0, 0, 1]);
    }
    accessors[0]["min"] = json!([0, 1, 2].map(|k| points.iter().map(|p| p[k]).min().unwrap()));
    accessors[0]["max"] = json!([0, 1, 2].map(|k| points.iter().map(|p| p[k]).max().unwrap()));
    let roots: Vec<_> = (0..nodes.as_array().unwrap().len()).collect();
    let mut doc = json!({"asset":{"version":"2.0","format":"mandrel-binary-1"},"scene":0,"scenes":[{"nodes":roots}],"nodes":nodes,"meshes":[{"primitives":[prim]}],"buffers":[{"byteLength":bin.len()}],"bufferViews":views,"accessors":accessors});
    if attributed {
        doc["skins"] = json!([{"joints":[2,3]}]);
        doc["meshes"][0]["weights"] = json!([1]);
    }
    let mut header = serde_json::to_vec(&doc).unwrap();
    header.resize(header.len().next_multiple_of(4), b' ');
    let mut out = b"MGB\0".to_vec();
    for word in [
        1,
        28 + (header.len() + bin.len()) as u32,
        header.len() as u32,
        0x4e4f534a,
    ] {
        out.extend(word.to_le_bytes());
    }
    out.extend(header);
    out.extend((bin.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(bin);
    fs::write(dir.join("source.mgb"), out).unwrap();
    dir
}
fn row<'a>(file: &'a [u8], name: &str, i: usize, width: usize) -> &'a [u8] {
    let end = 20 + u32::from_le_bytes(file[12..16].try_into().unwrap()) as usize;
    let doc: Value = serde_json::from_slice(&file[20..end]).unwrap();
    assert_ne!(doc["nodes"][0]["mesh"], doc["nodes"][1]["mesh"]);
    assert_eq!(doc["nodes"][1]["mesh"], 0);
    let idx = |v: &Value| v.as_u64().unwrap() as usize;
    let mesh = &doc["meshes"][idx(&doc["nodes"][0]["mesh"])];
    let a = &doc["accessors"][idx(&mesh["primitives"][0]["attributes"][name])];
    let v = &doc["bufferViews"][idx(&a["bufferView"])];
    let start = end + 8 + idx(&v["byteOffset"]) + i * width;
    &file[start..start + width]
}
fn run(dir: &Path, commands: Value, success: bool) -> Value {
    fs::write(dir.join("commands.json"), commands.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(dir)
        .args(["studio", "commands.json"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        success,
        "{} {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if !success {
        assert!(!dir.join("edited.mgb").exists());
        let error: Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(error["error"]["code"], "invalid_studio", "{error}");
        return Value::Null;
    }
    serde_json::from_slice::<Value>(&out.stdout).unwrap()["results"].take()
}
fn edit(dir: &Path, action: Value, success: bool) -> Value {
    let mut result = run(
        dir,
        json!([{"op":"open","path":"source.mgb"},{"op":"modify_region","spec":{"key":{"node":0,"primitive":0},"mode":"part"}},{"op":"mesh_edit","action":action},{"op":"save","path":"edited.mgb"}]),
        success,
    );
    if success { result[2].take() } else { result }
}
fn query(dir: &Path, vertices: &[usize]) -> Value {
    run(dir,json!([{"op":"open","path":"edited.mgb"},{"op":"query","key":{"node":0,"primitive":0},"vertices":vertices}]),true)[1].take()
}
const QUAD: [[i32; 3]; 4] = [[0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0]];
const FACES: [[u32; 3]; 2] = [[0, 1, 2], [0, 2, 3]];

#[test]
fn solidify_sheet_and_array_preserve_source_and_winding() {
    let dir = fixture("shell", &QUAD, &FACES, false);
    edit(
        &dir,
        json!({"kind":"solidify","faces":[0],"thickness_mm":250}),
        false,
    );
    let r = run(
        &dir,
        json!([{"op":"open","path":"source.mgb"},{"op":"modify_region","spec":{"key":{"node":0,"primitive":0},"mode":"part"}},
        {"op":"mesh_edit","action":{"kind":"solidify","faces":[0,1],"thickness_mm":250}},
        {"op":"mesh_edit","action":{"kind":"array","faces":(0..12).collect::<Vec<_>>(),"count":3,"delta_mm":[2000,0,0]}},
        {"op":"undo"},{"op":"query","key":{"node":0,"primitive":0},"vertices":[4]}, {"op":"redo"},
        {"op":"asset_fidelity","strict":true},{"op":"save","path":"edited.mgb"}]),
        true,
    );
    assert_eq!(r[2]["audit"]["boundary"], json!([]));
    assert_eq!(r[2]["audit"]["euler"], 2);
    assert_eq!(r[3]["audit"]["components"], 3);
    assert_eq!(r[3]["audit"]["faces"], 36);
    assert_eq!(r[5]["count"], 8);
    assert_eq!(r[7]["strict_ok"], true);
    let q = query(&dir, &[0, 4, 20]);
    assert_eq!(q["vertices"][0]["world_mm"], json!([0, 0, 0]));
    assert_eq!(q["vertices"][1]["world_mm"], json!([0, 0, -250]));
    assert_eq!(q["vertices"][2]["world_mm"], json!([4000, 0, -250]));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn textured_walls_preserve_skin_and_reverse_back_frame() {
    let dir = fixture("wall", &QUAD[..3], &FACES[..1], true);
    edit(
        &dir,
        json!({"kind":"solidify","faces":[0],"thickness_mm":250}),
        false,
    );
    let r = edit(
        &dir,
        json!({"kind":"solidify","faces":[0],"thickness_mm":250,"wall_uv":[[0,0],[1,1]]}),
        true,
    );
    assert_eq!(r["audit"]["faces"], 8);
    assert_eq!(r["wall_charts"]["quads"], 3);
    let file = fs::read(dir.join("edited.mgb")).unwrap();
    assert_eq!(&row(&file, "NORMAL", 3, 96)[64..], fixed(-1));
    assert_eq!(&row(&file, "TANGENT", 3, 128)[96..], fixed(-1));
    assert_eq!(row(&file, "_LABEL", 5, 4), [3, 32, 64, 255]);
    assert_eq!(row(&file, "JOINTS_0", 5, 4), [1, 0, 0, 0]);
    assert_eq!(row(&file, "WEIGHTS_0", 5, 4), [255, 0, 0, 0]);
    assert_ne!(
        row(&file, "TEXCOORD_0", 6, 64),
        row(&file, "TEXCOORD_0", 9, 64)
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn segmented_bevel_respects_both_adjacent_faces_and_width() {
    let dir = fixture(
        "bevel",
        &[[0, 0, 0], [1, 0, 0], [0, 1, 0], [0, 0, 1]],
        &[[0, 1, 2], [1, 0, 3]],
        false,
    );
    let bevel = |width| json!({"kind":"bevel","edge":[0,1],"width_mm":width,"segments":4});
    edit(&dir, bevel(500), false);
    let r = edit(&dir, bevel(125), true);
    assert_eq!(r["audit"]["faces"], 22);
    assert_eq!(r["audit"]["euler"], 1);
    let q = query(&dir, &[4, 6, 10]);
    assert_eq!(q["vertices"][0]["world_mm"][1], 125);
    assert_eq!(q["vertices"][1]["world_mm"][2], 125);
    let middle = &q["vertices"][2]["world_mm"];
    let quarter: Value = serde_json::from_str("31.25").unwrap();
    assert_eq!(middle[1], quarter);
    assert_eq!(middle[2], quarter);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn grid_fill_keeps_boundary_and_rejects_reversed_order() {
    let inner = [
        [-1, -1, 0],
        [0, -1, 0],
        [1, -1, 0],
        [1, 0, 0],
        [1, 1, 0],
        [0, 1, 0],
        [-1, 1, 0],
        [-1, 0, 0],
    ];
    let mut p = inner.to_vec();
    p.extend(inner.map(|v| v.map(|x| 2 * x)));
    let mut faces = vec![];
    for i in 0..8 {
        let j = (i + 1) % 8;
        faces.extend([[i + 8, j + 8, j], [i + 8, j, i]]);
    }
    let dir = fixture("grid", &p, &faces, false);
    edit(
        &dir,
        json!({"kind":"grid_fill","ring":[0,7,6,5,4,3,2,1],"span":2}),
        false,
    );
    let r = edit(
        &dir,
        json!({"kind":"grid_fill","ring":[0,1,2,3,4,5,6,7],"span":2}),
        true,
    );
    assert_eq!(r["audit"]["boundary_loops"], 1);
    assert_eq!(r["audit"]["faces"], 24);
    let q = query(&dir, &[0, 16]);
    assert_eq!(q["vertices"][0]["world_mm"], json!([-1000, -1000, 0]));
    assert_eq!(q["vertices"][1]["world_mm"], json!([0, 0, 0]));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn bridge_segments_and_unequal_loop_zipper() {
    for n in [3, 4] {
        let mut p = QUAD.to_vec();
        p.extend(QUAD[..n].iter().map(|&[x, y, _]| [x, y, 1]));
        let mut caps = vec![[0, 2, 1], [0, 3, 2], [4, 5, 6]];
        if n == 4 {
            caps.push([4, 6, 7]);
        }
        let dir = fixture(&format!("bridge-{n}"), &p, &caps, false);
        let r = edit(
            &dir,
            json!({"kind":"bridge","first":[0,1,2,3],"second":(4..4+n).collect::<Vec<_>>(),"segments":if n==4 {2}else{1}}),
            true,
        );
        assert_eq!(r["audit"]["boundary"], json!([]));
        assert_eq!(r["audit"]["euler"], 2);
        if n == 4 {
            assert_eq!(
                query(&dir, &[8])["vertices"][0]["world_mm"],
                json!([0, 0, 500])
            );
        }
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn remesh_splits_each_seam_row_with_its_own_provenance() {
    let p = [QUAD[0], QUAD[1], QUAD[2], QUAD[0], QUAD[2], QUAD[3]];
    let dir = fixture("seam", &p, &[[0, 1, 2], [3, 4, 5]], true);
    let action = |limit| json!({"kind":"remesh","faces":[0],"max_edge_mm":800,"max_splits":limit});
    edit(&dir, action(3), false);
    let r = edit(&dir, action(4), true);
    assert_eq!(r["audit"]["faces"], 6);
    assert_eq!(r["patch_triangles"], 4);
    let file = fs::read(dir.join("edited.mgb")).unwrap();
    assert_ne!(
        row(&file, "TEXCOORD_0", 7, 64),
        row(&file, "TEXCOORD_0", 9, 64)
    );
    assert_eq!(row(&file, "_LABEL", 7, 4), [1, 32, 64, 255]);
    assert_eq!(row(&file, "_LABEL", 9, 4), [4, 32, 64, 255]);
    assert_eq!(row(&file, "WEIGHTS_0", 7, 4), [128, 127, 0, 0]);
    let q = run(
        &dir,
        json!([{"op":"open","path":"edited.mgb"},{"op":"query","key":{"node":0,"primitive":0},"vertices":[7,9],"pose":{"time_s":0}}]),
        true,
    );
    for v in q[1]["vertices"].as_array().unwrap() {
        assert_eq!(v["world_mm"], json!([500, 500, 500]));
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn decimation_obeys_error_budget_and_preserves_open_rim() {
    for z in [0, 1] {
        let p = [[0, 0, 0], [2, 0, 0], [2, 2, 0], [0, 2, 0], [1, 1, z]];
        let dir = fixture(
            &format!("fan-{z}"),
            &p,
            &[[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]],
            false,
        );
        let r = edit(
            &dir,
            json!({"kind":"decimate","faces":[0,1,2,3],"target_triangles":2,"max_error_mm":0}),
            z == 0,
        );
        if z == 0 {
            assert_eq!(r["audit"]["faces"], 2);
            assert_eq!(r["error_bound_mm"], 0);
            assert_eq!(r["removed"], json!([4]));
            assert_eq!(
                r["audit"]["boundary"],
                json!([[0, 1], [0, 3], [1, 2], [2, 3]])
            );
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
