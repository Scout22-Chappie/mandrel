use super::*;

fn check(a: Value, b: Value, limit: i64, units: i64) -> Result<Value> {
    curve::check(
        serde_json::from_value(
            json!({"units_per_px":units,"limit_units":limit,"reference":a,"candidate":b}),
        )
        .unwrap(),
    )
}
#[test]
fn continuous_extrema_and_exact_tangencies() {
    for scale in [1i64, 13, 123456789123456] {
        let p = |x: i64, y: i64| [scale * x + i64::MIN / 2, scale * y + i64::MAX / 2];
        let a = json!([[p(0, 0), p(100, 0)]]);
        let b = json!([[p(100, 5), p(39, 5)], [p(0, 5), p(39, 5)]]);
        check(a.clone(), b.clone(), 5 * scale, 10 * scale).unwrap();
        let e = check(a.clone(), b, 5 * scale - 1, 10 * scale).unwrap_err();
        assert_eq!(e.code, "curve_limit_exceeded");
        let reverse_only = json!([[p(0, 0), p(100, 0)], [p(79, 0), p(79, 6)]]);
        let e = check(a.clone(), reverse_only, 5 * scale, 10 * scale)
            .unwrap_err()
            .details
            .unwrap();
        assert_eq!(e["reference_gaps"], json!([]));
        assert_eq!(e["candidate_gaps"][0]["segment"], 1);
        // End disks extend by 4 at height 3 and radius 5. Gap of 8 touches.
        for (x, expected) in [(48, true), (49, false)] {
            let b = json!([[p(0, 3), p(40, 3)], [p(x, 3), p(100, 3)]]);
            assert_eq!(check(a.clone(), b, 5 * scale, 10 * scale).is_ok(), expected);
        }
        // At height 2, radius 5: two irrational extensions √21 cover 9 but not 10.
        for (x, expected) in [(49, true), (50, false)] {
            let b = json!([[p(0, 2), p(40, 2)], [p(x, 2), p(100, 2)]]);
            assert_eq!(check(a.clone(), b, 5 * scale, 10 * scale).is_ok(), expected);
        }
    }
}
#[test]
fn oblique_and_reordered_subdivision() {
    for d in 1i64..40 {
        let a = json!([[[0, 0], [3 * d, 4 * d]]]);
        let b = json!([[[-4, 3], [3 * d - 4, 4 * d + 3]]]);
        check(a.clone(), b.clone(), 5, 10).unwrap();
        assert!(check(a.clone(), b, 4, 10).is_err());
        let split = (0..d)
            .rev()
            .map(|i| [[3 * i, 4 * i], [3 * i + 3, 4 * i + 4]])
            .collect::<Vec<_>>();
        check(a.clone(), json!(split), 0, 17).unwrap();
    }
    let a = json!([[[0, 0], [1, 0]]]);
    for invalid in [json!([]), json!([[[0, 0], [0, 0]]])] {
        assert_eq!(
            check(a.clone(), invalid, 0, 1).unwrap_err().code,
            "invalid_integer_asset"
        );
    }
    for (r, n) in [(1, 1), (0, 0), (-1, 2)] {
        assert!(check(a.clone(), a.clone(), r, n).is_err());
    }
}
#[test]
fn lexical_guard() {
    for token in [
        "1.0",
        "-0",
        "1E+4",
        "7e-3",
        "9223372036854775808",
        "-9223372036854775809",
    ] {
        assert_eq!(
            parse::<Value>(format!(r#"{{"x":{token}}}"#).as_bytes())
                .unwrap_err()
                .code,
            "integer_required"
        );
    }
    let valid = br#"["1.23\"-2e7",-9223372036854775808,9223372036854775807]"#;
    let a = parse::<Value>(valid).unwrap();
    assert_eq!(a[1], i64::MIN);
    assert_eq!(a[2], i64::MAX);
}
fn prism(id: &str, ring: Value, z: [i64; 2]) -> Result<Mesh> {
    let recipe: model::Prism =
        serde_json::from_value(json!({"id":id,"ring_nm":ring,"z_nm":z,"rgb":[1,2,3]})).unwrap();
    recipe.build()
}
#[test]
fn concave_reversed_split_mirror_and_limits() {
    let ring = vec![[0, 0], [10, 0], [10, 2], [4, 2], [4, 7], [0, 7]];
    let mut reversed = ring.clone();
    reversed.reverse();
    let mut split = ring.clone();
    split.insert(1, [2, 0]);
    for r in [ring, reversed, split] {
        let mut mesh = prism("piece", json!(r), [-5, 8]).unwrap();
        let inspect = mesh.inspect().unwrap();
        assert_eq!(
            inspect["signed_volume_times_six_nm3"],
            (40 * 13 * 6).to_string()
        );
        assert_eq!(inspect["boundary_edges"], 0);
        assert_eq!(inspect["inconsistent_edges"], 0);
        let mirror = Edit {
            part_id: "piece".into(),
            matrix: [[-2, 0, 0], [0, 2, 0], [0, 0, 2]],
            divisor: 2,
            offset_nm: [0; 3],
            max_displacement_nm: Some(20),
        };
        mesh.transform(&mirror).unwrap();
        assert_eq!(
            mesh.inspect().unwrap()["signed_volume_times_six_nm3"],
            inspect["signed_volume_times_six_nm3"]
        );
        assert_eq!(
            mesh.transform(&Edit {
                max_displacement_nm: Some(19),
                ..mirror
            })
            .unwrap_err()
            .code,
            "displacement_exceeded"
        );
    }
    for ring in [
        json!([[0, 0], [2, 2], [0, 2], [2, 0]]),
        json!([[0, 0], [3, 0], [2, 0], [2, 3]]),
        json!([[0, 0], [0, 0], [0, 4]]),
    ] {
        assert!(prism("x", ring, [1, 2]).is_err());
    }
}
#[test]
fn separation_axis_and_budget() {
    for k in [1, 2, 987654321] {
        let mut a = Asset {
            format: FORMAT.into(),
            parts: ["a", "b"]
                .into_iter()
                .map(|id| prism(id, json!([[0, 0], [4, 0], [4, 4], [0, 4]]), [0, 5]).unwrap())
                .collect(),
        };
        let separate = |budget: i64| -> model::Separate {
            serde_json::from_value(json!({"part_id":"a","direction":[k,k,0],"clearance_nm":2,"max_displacement_nm":budget})).unwrap()
        };
        assert_eq!(
            separate(8).apply(&mut a).unwrap_err().code,
            "displacement_exceeded"
        );
        let result = separate(9).apply(&mut a).unwrap();
        assert_eq!(result["peak_nm2"], "72");
        assert_eq!(result["after_dot_nm"], "4");
        assert_eq!(separate(0).apply(&mut a).unwrap()["peak_nm2"], "0");
    }
}
#[test]
fn chain_reopen_and_reject() {
    let mut m = prism("part", json!([[-7, -3], [4, 0], [5, 6]]), [0, 11]).unwrap();
    let original = serde_json::to_vec(&m).unwrap();
    let mut action = Edit {
        part_id: m.id.clone(),
        matrix: [[1, 0, 0], [0, 1, 0], [0, 0, 1]],
        divisor: 1,
        offset_nm: [3, 4, 0],
        max_displacement_nm: Some(5),
    };
    for i in 0..256 {
        if i == 128 {
            action.offset_nm = [-3, -4, 0];
        }
        m.transform(&action).unwrap();
        m = parse(&serde_json::to_vec(&m).unwrap()).unwrap();
        m.inspect().unwrap();
    }
    assert_eq!(serde_json::to_vec(&m).unwrap(), original);
    action.divisor = 2;
    assert_eq!(m.transform(&action).unwrap_err().code, "off_lattice");
    action.divisor = 1;
    action.offset_nm = [i64::MAX, 0, 0];
    assert_eq!(
        m.transform(&action).unwrap_err().code,
        "coordinate_overflow"
    );
}

#[test]
fn saved_outline_preserves_hole_and_rejects_tampering() {
    let mut vertices = vec![];
    let mut segments = vec![];
    for d in [0, 11] {
        let ring = [[d, d], [31 - d, d], [31 - d, 31 - d], [d, 31 - d]];
        for (i, [x, y]) in ring.iter().copied().enumerate() {
            vertices.push([x, y, 0]);
            segments.push([[x, y], ring[(i + 1) % 4]]);
        }
    }
    let mut faces = vec![];
    for i in 0..4 {
        let j = (i + 1) % 4;
        faces.extend([[i, j, j + 4], [j + 4, i + 4, i]]);
    }
    let mut a = Asset {
        format: FORMAT.into(),
        parts: vec![Mesh {
            id: "rim".into(),
            rgb: [5; 3],
            vertices_nm: vertices,
            faces,
        }],
    };
    let path = std::env::temp_dir().join(format!(
        "mandrel-ring-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let job = |parts: Value| -> outline::Contract {
        serde_json::from_value(json!({"source":path,"origin_nm":[0,0],"step_nm":2,"units_per_px":2,"limit_units":0,"parts":parts})).unwrap()
    };
    let targets = json!([{"part_id":"rim","reference":segments}]);
    publish(&[(&path, &serde_json::to_vec(&a).unwrap())], || Ok(())).unwrap();
    let r = outline::check(job(targets.clone())).unwrap();
    assert_eq!(r["parts"][0]["boundary"].as_array().unwrap().len(), 8);
    assert_eq!(
        outline::check(job(json!([]))).unwrap_err().code,
        "part_set_mismatch"
    );
    assert_eq!(
        outline::check(job(json!([{"part_id":"rim","reference":segments[..4]}])))
            .unwrap_err()
            .code,
        "curve_limit_exceeded"
    );
    a.parts[0].faces.extend([[4, 5, 6], [4, 6, 7]]);
    std::fs::write(&path, serde_json::to_vec(&a).unwrap()).unwrap();
    let e = outline::check(job(targets.clone())).unwrap_err();
    assert_eq!(e.code, "curve_limit_exceeded");
    assert_eq!(
        e.details.unwrap()["parts"][0]["distance"]["reference_gaps"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    a.parts.push(
        prism(
            "inside",
            json!([[10, 10], [20, 10], [20, 20], [10, 20]]),
            [-2, 2],
        )
        .unwrap(),
    );
    std::fs::write(&path, serde_json::to_vec(&a).unwrap()).unwrap();
    assert_eq!(
        outline::check(job(targets.clone())).unwrap_err().code,
        "part_set_mismatch"
    );
    let mut both = targets;
    both.as_array_mut()
        .unwrap()
        .push(json!({"part_id":"inside","reference":segments}));
    assert_eq!(outline::check(job(both)).unwrap_err().code, "inconclusive");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn rollback_keeps_existing_output() {
    let d = std::env::temp_dir().join(format!(
        "mandrel-publish-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&d).unwrap();
    let a = d.join("one");
    let b = d.join("two");
    std::fs::write(&b, b"existing").unwrap();
    assert_eq!(
        publish(&[(&a, b"new"), (&b, b"new")], || Ok(()))
            .unwrap_err()
            .code,
        "io"
    );
    assert!(!a.exists());
    assert_eq!(std::fs::read(&b).unwrap(), b"existing");
    assert_eq!(
        publish(&[(&a, b"new")], || Err(bad("mismatch")))
            .unwrap_err()
            .code,
        "invalid_integer_asset"
    );
    assert!(!a.exists());
    std::fs::remove_file(b).unwrap();
    std::fs::remove_dir(d).unwrap();
}

#[test]
fn exact_json_strings_and_structural_rejection() {
    let data = br#"{"\u7ec4\u4ef6":["\ud83d\udee0","\\\/\b\f\n\t\r\"",true,false,null]}"#;
    assert_eq!(
        parse::<Value>(data).unwrap(),
        json!({"组件":["🛠","\\/\u{8}\u{c}\n\t\r\"",true,false,null]})
    );
    for invalid in [
        r#"{"x":1,"\u0078":2}"#,
        r#""\udc00""#,
        r#""\ud801x""#,
        r#""\ud801\u0041""#,
        r#""\z""#,
        r#""\u00""#,
        r#"{"a":1,}"#,
        "[1,]",
        "0 0",
        "01",
        "-",
        "truefalse",
        "[",
        "{}]",
        "",
    ] {
        assert!(parse::<Value>(invalid.as_bytes()).is_err(), "{invalid}");
    }
    assert!(parse::<Value>(&[34, 255, 34]).is_err());
    assert_eq!(
        parse::<Value>(&[b'['; 129]).unwrap_err().code,
        "resource_limit"
    );
}

fn assembly() -> Asset {
    Asset {
        format: FORMAT.into(),
        parts: ["a", "b"]
            .into_iter()
            .map(|id| prism(id, json!([[0, 0], [2, 0], [0, 2]]), [0, 5]).unwrap())
            .collect(),
    }
}
fn fit_job(parts: Value, rows: Value) -> Result<Value> {
    let fit: fit::Fit =
        serde_json::from_value(json!({"movable":parts,"constraints":rows})).unwrap();
    let mut a = assembly();
    let result = fit.apply(&mut a)?;
    let b: Asset = parse(&serde_json::to_vec(&a).unwrap()).unwrap();
    assert!(b == a);
    for m in b.parts {
        if let Some(offset) = result["translations_nm"].get(&m.id) {
            assert_eq!(*offset, json!(m.vertices_nm[0]));
        }
    }
    Ok(result)
}
#[test]
fn joint_exact_optimum_and_multipliers() {
    let x = json!({"axes":[true,false,false],"max_displacement_nm":100});
    let freedom = json!({"a":x,"b":x});
    let eq = json!({"terms":[{"part_id":"a","vertex":0,"axis":[-1,0,0]},{"part_id":"b","vertex":0,"axis":[1,0,0]}],"target_nm":12});
    let a = json!({"terms":[{"part_id":"a","vertex":0,"axis":[1,0,0]}],"target_nm":0,"weight":3});
    let b = json!({"terms":[{"part_id":"b","vertex":0,"axis":[1,0,0]}],"target_nm":0,"weight":1});
    for rows in [json!([eq, a, b]), json!([b, a, eq, eq])] {
        let report = fit_job(freedom.clone(), rows).unwrap();
        assert_eq!(report["translations_nm"], json!({"a":[-3,0,0],"b":[9,0,0]}));
        assert_eq!(report["weighted_squared_error"], "108");
    }
    assert_eq!(
        fit_job(freedom.clone(), json!([eq])).unwrap_err().code,
        "unobservable"
    );
    let mut conflict = eq.clone();
    conflict["target_nm"] = json!(11);
    assert_eq!(
        fit_job(freedom.clone(), json!([eq, conflict]))
            .unwrap_err()
            .code,
        "constraint_conflict"
    );
    assert_eq!(
        fit_job(freedom.clone(), json!([a, b, conflict]))
            .unwrap_err()
            .code,
        "off_lattice"
    );
    let mut locked = freedom;
    locked["b"]["max_displacement_nm"] = json!(8);
    assert_eq!(
        fit_job(locked, json!([eq, a, b])).unwrap_err().code,
        "displacement_exceeded"
    );
    assert_eq!(
        fit_job(json!({"b":x}), json!([eq])).unwrap()["translations_nm"]["b"],
        json!([12, 0, 0])
    );
}
#[test]
fn near_parallel_integer_observations() {
    let x = json!({"a":{"axes":[true,true,false],"max_displacement_nm":2}});
    for k in [1i64, 1 << 52, i64::MAX - 2] {
        let eq = |n: i64| json!({"terms":[{"part_id":"a","vertex":0,"axis":[n,n+1,0]}],"target_nm":-1,"weight":1});
        let report = fit_job(x.clone(), json!([eq(k), eq(k + 1)])).unwrap();
        assert_eq!(report["translations_nm"]["a"], json!([1, -1, 0]));
        assert_eq!(report["weighted_squared_error"], "0");
    }
}

fn solid(shape: Value, pm: u32) -> Result<Mesh> {
    let wire = json!({"id":"formed","rgb":[73,15,82],"shape":shape,"max_error_pm":pm});
    parse::<model::Solid>(&serde_json::to_vec(&wire).unwrap())?.build()
}
#[test]
fn solids_lattice_and_winding() {
    for k in [1i64, 3, 10001, 9_007_199_254_740_993] {
        let p = solid(
            json!({"type":"frustum","radius_nm":k,"top_radius_nm":k,"height_nm":6,"segments":4}),
            0,
        )
        .unwrap();
        let r = p.inspect().unwrap();
        assert_eq!(r["bounds_nm"], json!([[-k, -3, -k], [k, 3, k]]));
        assert_eq!(
            r["signed_volume_times_six_nm3"],
            (Z::from(k) * k * 72i32).to_string()
        );
    }
    for shape in [
        json!({"type":"prism","ring_nm":[[0,0],[6000,0],[6000,5000],[3000,3000],[0,5000]],"height_nm":700,"bevel_nm":{"radius":65,"segments":3}}),
        json!({"type":"lathe","profile_nm":[{"r":0,"y":-100},{"r":500,"y":-100,"fillet":30},{"r":400,"y":100},{"r":0,"y":100}],"segments":23,"fillet_segments":4}),
        json!({"type":"sphere","radius_nm":1300,"segments":33,"rings":10}),
        json!({"type":"cylinder","radius_nm":2500,"height_nm":3000,"segments":48,"socket_nm":{"radius":800,"depth":900,"chamfer":150}}),
        json!({"type":"frustum","radius_nm":2000,"top_radius_nm":850,"height_nm":1701,"segments":33,"wall_nm":100}),
    ] {
        let m = solid(shape, 867).unwrap();
        let r = m.inspect().unwrap();
        for field in ["boundary_edges", "nonmanifold_edges", "inconsistent_edges"] {
            assert_eq!(r[field], 0);
        }
        assert!(
            r["signed_volume_times_six_nm3"]
                .as_str()
                .unwrap()
                .parse::<Z>()
                .unwrap()
                .is_positive()
        );
        let bytes = serde_json::to_vec(&m).unwrap();
        assert!(parse::<Mesh>(&bytes).unwrap() == m);
    }
}
#[test]
fn solids_budget_and_degeneracy() {
    let prism = json!({"type":"prism","ring_nm":[[0,0],[50,0],[50,30],[0,30]],"height_nm":7});
    assert!(solid(prism.clone(), 499).is_err());
    assert!(solid(prism, 500).is_ok());
    for shape in [
        json!({"type":"prism","ring_nm":[[0,0],[3,3],[0,3],[3,0]],"height_nm":6}),
        json!({"type":"sphere","radius_nm":1,"rings":40,"segments":40}),
        json!({"type":"frustum","radius_nm":30,"height_nm":70,"top_radius_nm":20,"segments":3,"wall_nm":20}),
        json!({"type":"cylinder","radius_nm":100,"height_nm":200,"segments":32,"bevel_nm":{"radius":100,"segments":8}}),
    ] {
        assert!(solid(shape, 1000).is_err());
    }
}

#[test]
fn rational_shell_stores_join_and_variable_depth_in_nanometres() {
    let mut patch = json!({
        "type":"parametric_surface","degree_u":2,"degree_v":1,
        "knots_u":[0,0,0,1,4,4,4],"weights":[[1,1,3,1],[1,1,3,1]],
        "control_nm":[[[0,0,0],[100,0,0],[300,0,0],[400,0,0]],
                      [[0,500,0],[100,500,0],[300,500,0],[400,500,0]]],
        "thickness_nm":[[20,30,50,60],[20,30,50,60]],"tolerance_nm":500
    });
    let part = solid(patch.clone(), 0).unwrap();
    assert!(part.vertices_nm.contains(&[200, 500, -40]));
    assert_eq!(
        part.inspect().unwrap()["signed_volume_times_six_nm3"],
        (6 * 400 * 500 * 40).to_string()
    );
    patch["thickness_nm"][0] = json!([20, 30]);
    assert_eq!(solid(patch, 0).err().unwrap().code, "invalid_surface");
}

#[test]
fn spline_lattice_and_heightfield_storage() {
    let control = (0..4)
        .map(|j| (0..4).map(|i| [1000 * i, 1500 * j, 0]).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let patch = json!({"type":"parametric_surface","control_nm":control,"thickness_nm":400,"tolerance_nm":1});
    let base = solid(patch.clone(), 0).unwrap();
    assert_eq!(
        base.inspect().unwrap()["bounds_nm"],
        json!([[0, 0, -400], [3000, 4500, 0]])
    );
    let lattice = |dx| json!({"type":"ffd","source":patch,"displacements_nm":vec![vec![[[0,0,0],[dx,0,0]];2];2]});
    let warped = solid(lattice(500), 0).unwrap();
    assert_eq!(
        warped.inspect().unwrap()["signed_volume_times_six_nm3"],
        (6i64 * 3500 * 4500 * 400).to_string()
    );
    assert!(solid(lattice(-3000), 0).is_err());
    let grid = |rows: Value| json!({"type":"heightfield","grid_nm":{"size":[600,300],"samples":rows,"thickness":30,"amplitude":3}});
    let field = solid(grid(json!([[1, 3, 1], [1, 3, 1]])), 0).unwrap();
    assert_eq!(
        field.inspect().unwrap()["signed_volume_times_six_nm3"],
        (6 * 600 * 300 * 36).to_string()
    );
    assert!(solid(grid(json!([[0, 3], [1, -10]])), 0).is_err());
}
#[test]
fn large_coordinate_save_reload_and_outline_rejection() {
    let dir = std::env::temp_dir().join(format!("mandrel-station-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("body.nm.json");
    let job = dir.join("build.json");
    let reference = dir.join("expected.json");
    let target = 8_192_000_000_000i64;
    let step = 1_000_000i64;
    // Original camera principal (160,120), 1 pixel/mm, world +Y opposite screen Y.
    let points = [
        [160_000_000i64, 40_000_000],
        [222_500_000, 40_000_000],
        [222_500_000, 165_000_000],
        [160_000_000, 165_000_000],
    ];
    let ring = points.map(|[x, y]| [target + x - 160 * step, 120 * step - y]);
    let contract: Vec<_> = (0..4)
        .map(|i| [points[i], points[(i + 1) % 4]].map(|[x, y]| [x, -y]))
        .collect();
    let build = json!({"extrude":[{"id":"body","rgb":[97,51,22],"ring_nm":ring,"z_nm":[-6000000,6000000]}],
        "edits":[{"part_id":"body","matrix":[[1,0,0],[0,1,0],[0,0,1]],"divisor":1,"offset_nm":[489000,0,0]}],"save":source});
    std::fs::write(&job, serde_json::to_vec(&build).unwrap()).unwrap();
    std::fs::write(&reference,serde_json::to_vec(&json!({"source":source,"origin_nm":[target-160*step,120*step],"step_nm":step,
        "units_per_px":step,"limit_units":500000,"parts":[{"part_id":"body","reference":contract}]})).unwrap()).unwrap();
    run(&[job.to_string_lossy().into_owned()]).unwrap();
    let args = [
        "outline".to_owned(),
        reference.to_string_lossy().into_owned(),
    ];
    assert_eq!(run(&args).unwrap()["within_limit"], true);
    let mut saved: Asset = read(&source).unwrap();
    let part = &mut saved.parts[0];
    for p in &part.vertices_nm {
        assert!(ring.contains(&[p[0] - 489000, p[1]]));
        assert_eq!(p[2].abs(), 6000000);
    }
    // Inject a displacement above the original half-pixel gate on disk.
    for p in &mut part.vertices_nm {
        p[0] += 500001 - 489000;
    }
    std::fs::write(&source, serde_json::to_vec(&saved).unwrap()).unwrap();
    assert_eq!(run(&args).unwrap_err().code, "curve_limit_exceeded");
    for p in [source, reference, job] {
        std::fs::remove_file(p).unwrap();
    }
    std::fs::remove_dir(dir).unwrap();
}
