//! Public discovery and structured feedback against an unsupported flat patch.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
};

const CLI: &str = env!("CARGO_BIN_EXE_mandrel");

#[test]
fn fillet_cli_and_mcp_keep_flat_surfaces_unmodified() {
    let dir = std::env::temp_dir().join(format!(
        "mandrel-fillet-rpc-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("flat.obj"),
        "o flat\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1 2 3\nf 1 3 4\n",
    )
    .unwrap();
    let key = json!({"node":0,"primitive":0});
    let steps = json!([
        {"op":"open","path":"flat.obj"},
        {"op":"region","key":key,"vertices":[0,1,2,3],"lock_boundary":false},
        {"op":"scene_query","section":"history"},
        {"op":"detect_fillet","key":key,"scope":"selection"},
        {"op":"repair_fillet_auto","key":key,"scope":"selection","max_displacement_mm":1},
        {"op":"analyze_curvature","key":key,"scope":"selection"},
        {"op":"scene_query","section":"history","revision":{"$step":2,"pointer":"/revision"}},
        {"op":"asset_fidelity","strict":true}
    ]);
    fs::write(dir.join("job.json"), steps.to_string()).unwrap();
    let out = Command::new(CLI)
        .current_dir(&dir)
        .args(["studio", "job.json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let cli: Value = serde_json::from_slice(&out.stdout).unwrap();
    let results = &cli["results"];
    assert_eq!(results[3]["fillets"], json!([]));
    assert_eq!(results[4]["status"], "fillet_not_found");
    assert_eq!(results[4]["committed"], false);
    assert_eq!(results[5]["curvature"]["max_abs_principal_per_mm"], 0);
    assert_eq!(results[2]["items"], results[6]["items"]);
    assert_eq!(results[7]["byte_identical"], true);

    let mut process = Command::new(CLI)
        .current_dir(&dir)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = process.stdin.take().unwrap();
    for (i, (tool, args)) in [
        ("capabilities", json!({})),
        ("describe_schema", json!({"name":"variable_fillet"})),
        ("studio", json!({"commands":steps})),
        (
            "studio",
            json!({"commands":[{"op":"repair_fillet","budget":{"max_displacment_mm":1}}]}),
        ),
        (
            "studio",
            json!({"commands":[{"op":"scene_query","section":"history"}]}),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        writeln!(input, "{}", json!({"jsonrpc":"2.0","id":i,"method":"tools/call","params":{"name":tool,"arguments":args}})).unwrap();
    }
    drop(input);
    let out = process.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let rpc: Vec<_> = std::str::from_utf8(&out.stdout)
        .unwrap()
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).unwrap()["result"]["structuredContent"].take()
        })
        .collect();
    assert!(
        rpc[0]["fillet_operations"]
            .as_array()
            .unwrap()
            .contains(&json!("repair_fillet_auto"))
    );
    let station = &rpc[1]["properties"]["radius_profile"]["items"];
    assert_eq!(station["properties"]["radius_mm"]["unit"], "mm");
    assert_eq!(station["additionalProperties"], false);
    assert_eq!(rpc[2]["results"][5]["curvature"], results[5]["curvature"]);
    assert_eq!(
        rpc[3]["error"]["details"]["parameter"],
        "max_displacment_mm"
    );
    assert_eq!(rpc[3]["error"]["details"]["rollback_status"], "not_started");
    assert_eq!(rpc[4]["results"][0]["items"], results[2]["items"]);
    fs::remove_dir_all(dir).unwrap();
}
