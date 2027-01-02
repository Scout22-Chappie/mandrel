use crate::{
    cli::{Options, PASSES},
    d3d::{ONE_SAMPLE, dx},
    error::Result,
    render::{FORMAT, Renderer},
    scene::Scene,
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WAIT_FAILED, WPARAM},
        Graphics::{Direct3D11::ID3D11Texture2D, Dxgi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::{self, HSTRING, w},
};

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_DESTROY {
            PostQuitMessage(0);
            LRESULT(0)
        } else {
            DefWindowProcW(hwnd, msg, w, l)
        }
    }
}

fn window(width: u32, height: u32) -> Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)
            .map_err(|e| dx("GetModuleHandleW", e))?
            .into();
        let class = WNDCLASSW {
            hInstance: instance,
            lpszClassName: w!("MandrelPreview"),
            lpfnWndProc: Some(window_proc),
            hCursor: LoadCursorW(None, IDC_ARROW).map_err(|e| dx("LoadCursorW", e))?,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(dx("RegisterClassW", core::Error::from_thread()));
        }
        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut rect = RECT {
            right: width as i32,
            bottom: height as i32,
            ..Default::default()
        };
        AdjustWindowRect(&mut rect, style, false).map_err(|e| dx("AdjustWindowRect", e))?;
        CreateWindowExW(
            Default::default(),
            class.lpszClassName,
            &HSTRING::from(crate::PRODUCT),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
            None,
            None,
            Some(instance),
            None,
        )
        .map_err(|e| dx("CreateWindowExW", e))
    }
}

pub fn preview(
    scene: &Scene,
    opts: &Options,
    once: bool,
    fps: u32,
    maps: Option<&crate::maps::Maps>,
) -> Result<Value> {
    let mut renderer = Renderer::new(scene, opts, maps)?;
    let gpu = &renderer.gpu;
    let hwnd = window(renderer.width, renderer.height)?;
    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: renderer.width,
        Height: renderer.height,
        Format: FORMAT,
        SampleDesc: ONE_SAMPLE,
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        ..Default::default()
    };
    let mut pass = opts.pass;
    let mut frames = 0u64;
    let period = Duration::from_nanos(1_000_000_000u64.div_ceil(u64::from(fps)));
    let mut minimum: Option<Duration> = None;
    let mut last: Option<Instant> = None;
    unsafe {
        let swap = gpu.check(
            "CreateSwapChainForHwnd",
            gpu.factory
                .CreateSwapChainForHwnd(&gpu.device, hwnd, &desc, None, None),
        )?;
        gpu.check(
            "MakeWindowAssociation",
            gpu.factory
                .MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER),
        )?;
        let back = gpu.check("GetBuffer(0)", swap.GetBuffer::<ID3D11Texture2D>(0))?;
        let mut caption = None;
        let mut present = |pass| -> Result<Instant> {
            if caption != Some(pass) {
                let name = serde_json::to_value(pass).expect("pass name");
                let title = HSTRING::from(format!(
                    "{}   [{}]   {fps} FPS max   1-5 Geometry   Space Cycle   Esc Close",
                    crate::PRODUCT,
                    name.as_str().expect("pass string")
                ));
                SetWindowTextW(hwnd, &title).map_err(|e| dx("SetWindowTextW", e))?;
                caption = Some(pass);
            }
            renderer.draw(pass)?;
            let gpu = &renderer.gpu;
            gpu.ctx.CopyResource(&back, &renderer.color);
            gpu.check("CopyResource(preview)", Ok(()))?;
            let now = Instant::now();
            if let Some(previous) = last.replace(now) {
                let elapsed = now - previous;
                minimum = Some(minimum.map_or(elapsed, |m| m.min(elapsed)));
            }
            gpu.check("Present", swap.Present(0, DXGI_PRESENT(0)).ok())?;
            frames += 1;
            Ok(now + period)
        };
        let _ = ShowWindow(hwnd, if once { SW_SHOWNOACTIVATE } else { SW_SHOW });
        let mut due = present(pass)?;
        if once {
            DestroyWindow(hwnd).map_err(|e| dx("DestroyWindow", e))?;
        } else {
            let mut msg = MSG::default();
            let mut dirty = false;
            loop {
                // Coalesce paint/key bursts. Keep pumping close and input
                // messages even at 1 FPS, and sleep indefinitely when idle.
                if dirty && Instant::now() >= due {
                    due = present(pass)?;
                    dirty = false;
                }
                if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let timeout = if dirty {
                        due.saturating_duration_since(Instant::now())
                            .as_nanos()
                            .div_ceil(1_000_000) as u32
                    } else {
                        u32::MAX
                    };
                    if MsgWaitForMultipleObjectsEx(None, timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
                        == WAIT_FAILED
                    {
                        return Err(dx(
                            "MsgWaitForMultipleObjectsEx",
                            core::Error::from_thread(),
                        ));
                    }
                    continue;
                }
                if msg.message == WM_QUIT {
                    break;
                }
                if msg.message == WM_KEYDOWN {
                    match msg.wParam.0 {
                        0x1b => {
                            dirty = false;
                            DestroyWindow(hwnd).map_err(|e| dx("DestroyWindow", e))?;
                            continue;
                        }
                        0x20 => {
                            let current = pass as usize;
                            pass = (1..=PASSES.len())
                                .map(|offset| PASSES[(current + offset) % PASSES.len()])
                                .find(|p| {
                                    (*p != crate::cli::Pass::FiberAlpha || scene.groomed())
                                        && (scene.bake.is_some() || !p.needs_bake())
                                })
                                .expect("geometry pass");
                            dirty = true;
                            continue;
                        }
                        key @ 0x31..=0x35 => {
                            pass = PASSES[key - 0x31];
                            dirty = true;
                            continue;
                        }
                        _ => {}
                    }
                }
                if msg.message == WM_CLOSE {
                    dirty = false;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if msg.message == WM_PAINT {
                    dirty = true;
                }
            }
        }
        renderer
            .gpu
            .check("preview", renderer.gpu.device.GetDeviceRemovedReason())?;
    }
    let mut report = json!({"adapter":renderer.gpu.info,"frames_presented":frames,"fps_limit":fps,"min_present_interval_ns":minimum.map(|v|v.as_nanos() as u64),"pass":pass,"view":opts.view,"only":opts.only});
    if let Some(plane) = opts.clip {
        report["clip"] = json!(plane);
        report["sections"] = renderer.sections;
    }
    Ok(report)
}
