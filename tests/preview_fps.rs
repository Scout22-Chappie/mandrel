#![cfg(feature = "hardware-tests")]
use serde_json::Value;
use std::{
    fs,
    process::{Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::{
            FindWindowW, GetWindowThreadProcessId, PostMessageW, WM_KEYDOWN,
        },
    },
    core::w,
};

#[test]
fn preview_fps_hardware() {
    let dir = std::env::temp_dir().join(format!("mandrel-fps-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("panel.json"),r#"{"materials":[{"id":"mat","color":[120,70,25]}],"parts":[{"part_id":"panel","material":"mat","shape":{"type":"box","size":[2,1,1]}}]}"#).unwrap();
    for (limit, once) in [(60, true), (240, true), (5, false)] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mandrel"));
        cmd.current_dir(&dir).args([
            "preview",
            "panel.json",
            "--pass",
            "normal",
            "--size",
            "128",
            "--adapter",
            "hardware",
        ]);
        if limit != 60 {
            cmd.args(["--fps", &limit.to_string()]);
        }
        if once {
            cmd.arg("--once");
        }
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if !once {
            let deadline = Instant::now() + Duration::from_secs(60);
            let hwnd = loop {
                let mut owner = 0;
                if let Ok(h) = unsafe { FindWindowW(w!("MandrelPreview"), None) } {
                    unsafe {
                        GetWindowThreadProcessId(h, Some(&mut owner));
                    }
                    if owner == child.id() {
                        break h;
                    }
                }
                if Instant::now() > deadline || child.try_wait().unwrap().is_some() {
                    if child.try_wait().unwrap().is_none() {
                        child.kill().unwrap();
                    }
                    panic!(
                        "preview window unavailable: {:?}",
                        child.wait_with_output().unwrap()
                    );
                }
                sleep(Duration::from_millis(15));
            };
            let key =
                |v| unsafe { PostMessageW(Some(hwnd), WM_KEYDOWN, WPARAM(v), LPARAM(0)).unwrap() };
            for _ in 0..30 {
                key(0x33);
                key(0x34);
                sleep(Duration::from_millis(20));
            }
            sleep(Duration::from_millis(300));
            key(0x1b);
        }
        let result = child.wait_with_output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let report: Value = serde_json::from_slice(&result.stdout).unwrap();
        println!("{report}");
        assert_eq!(report["adapter"]["actual"], "hardware");
        assert_eq!(report["fps_limit"], limit);
        if once {
            assert_eq!(report["frames_presented"], 1);
        } else {
            assert!(report["frames_presented"].as_u64().unwrap() >= 2);
            assert_eq!(report["pass"], "depth");
            assert!(report["min_present_interval_ns"].as_u64().unwrap() >= 200_000_000);
        }
    }
}
