use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
pub fn baseline() -> Value {
    serde_json::from_str(include_str!("../../acceptance/requirements.json")).unwrap()
}
pub fn example() -> Vec<Value> {
    serde_json::from_str(include_str!("../../acceptance/single-view.json")).unwrap()
}
pub fn fixture(name: &str) -> PathBuf {
    let expected = &baseline()["known"];
    let corners: Vec<[i64; 2]> = expected["outer_px"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            std::array::from_fn(|i| {
                let token = p[i].as_number().unwrap().to_string();
                let (whole, frac) = token.split_once('.').unwrap_or((&token, ""));
                let numerator = format!("{whole}{frac}").parse::<i64>().unwrap() * 8;
                let scale = 10i64.pow(frac.len() as u32);
                assert_eq!(
                    numerator % scale,
                    0,
                    "baseline corner off the 1/8 pixel lattice"
                );
                numerator / scale
            })
        })
        .collect();
    draw(name, |px, py| {
        (0..4).all(|k| {
            let [a, b] = corners[k];
            let [c, d] = corners[(k + 1) % 4];
            (c - a) * (py - b) >= (d - b) * (px - a)
        })
    })
}
/// Supply the original sixteen sample positions in eighths of a pixel.
pub fn draw(name: &str, contains: impl Fn(i64, i64) -> bool) -> PathBuf {
    let dir = std::env::current_dir().unwrap().join(format!(
        "target/alignment-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let mut rgb = vec![];
    for y in 0..240 {
        for x in 0..320 {
            let mut inside = 0;
            for j in 0..4 {
                for i in 0..4 {
                    let px = 8 * x + 2 * i + 1;
                    let py = 8 * y + 2 * j + 1;
                    if contains(px, py) {
                        inside += 1
                    }
                }
            }
            rgb.extend([15 + inside * 14; 3]);
        }
    }
    let mut enc = png::Encoder::new(fs::File::create(dir.join("fixture.png")).unwrap(), 320, 240);
    enc.set_color(png::ColorType::Rgb);
    enc.write_header().unwrap().write_image_data(&rgb).unwrap();
    println!("{}", dir.display());
    dir
}
pub fn run(dir: &Path, job: &[Value], success: bool) -> Value {
    fs::write(
        dir.join("job.json"),
        serde_json::to_vec_pretty(job).unwrap(),
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(dir)
        .args(["studio", "job.json"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        success,
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(if success { &out.stdout } else { &out.stderr }).unwrap();
    if success {
        if job.iter().any(|v| v["op"] == "save_verified") {
            fs::write(
                dir.join("verified-task.json"),
                serde_json::to_vec_pretty(job).unwrap(),
            )
            .unwrap();
            fs::write(dir.join("verified-result.json"), &out.stdout).unwrap();
        }
        v["results"].clone()
    } else {
        v["error"].clone()
    }
}
