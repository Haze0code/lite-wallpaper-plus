//! Plays one asset through the real media engine in an ordinary window, so it can
//! be checked and measured without touching the desktop wallpaper.
//! Usage: scene_preview <image|gif|video> <path> <seconds> [width height]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use litewall_core::config::Config;
use litewall_core::coverage::Certificate;
use litewall_core::policy::{Generations, INVALID_HOST};
use litewall_core::presenters::{OutputIdentity, OutputRecord};
use litewall_core::settings::PlaybackSettings;
use litewall_core::{Error, Result};
use litewall_media::session::{Binding, VideoSession};
use litewall_win::process::sample_current;
use litewall_win::strings::to_wide;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, PeekMessageW, RegisterClassW, ShowWindow,
    TranslateMessage, MSG, PM_REMOVE, SW_SHOWNOACTIVATE, WNDCLASSW, WS_EX_NOACTIVATE, WS_POPUP,
};

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

fn window(title: &str, width: i32, height: i32) -> Result<HWND> {
    let instance = unsafe { GetModuleHandleW(None) }.map_err(|e| Error::new(e.to_string()))?;
    let class = w!("LiteWallpaperScenePreview");
    let description = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        hInstance: instance.into(),
        lpszClassName: class,
        ..Default::default()
    };
    unsafe { RegisterClassW(&description) };
    let title = to_wide(title);
    let window = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE,
            class,
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            // Large windows are placed off screen so measuring stays unobtrusive.
            if width > 960 { -20_000 } else { 0 },
            0,
            width,
            height,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }
    .map_err(|e| Error::new(e.to_string()))?;
    unsafe {
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
    }
    Ok(window)
}

fn pump(duration: Duration) {
    let end = Instant::now() + duration;
    let mut message = MSG::default();
    while Instant::now() < end {
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        return Err(Error::new(
            "usage: scene_preview <image|gif|video> <path> <seconds> [width height]",
        ));
    }
    let kind = args[0].clone();
    let path = PathBuf::from(&args[1]);
    let seconds: u64 = args[2].parse().map_err(|_| Error::new("seconds"))?;
    let size = |index: usize, default| {
        args.get(index)
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let (width, height) = (size(3, 960), size(4, 540));
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };

    let host = window("LiteWallpaper scene preview", width, height)?;
    let control = window("LiteWallpaper scene control", 1, 1)?;

    let generations = Generations {
        shell: 1,
        host: 1,
        graphics: 1,
        media: 1,
    };
    let identity = OutputIdentity {
        id: 1,
        incarnation: 1,
    };
    let output = Arc::new(OutputRecord::new(
        identity,
        generations,
        INVALID_HOST,
        Certificate::default(),
    ));
    let settings = PlaybackSettings::default();
    let config = Config {
        kind,
        path: path.to_string_lossy().into_owned(),
        fit: "fill".into(),
        active: true,
        settings: settings.clone(),
        ..Config::default()
    };
    let binding = Binding {
        window: host,
        output: output.clone(),
        fit: "fill".into(),
        expected_adapter: 0,
        assignment: config.clone(),
        effective_rate: settings.effective_rate(false),
    };
    let mut session = VideoSession::new(control, config, vec![binding])?;
    session.set_ignore_dxgi_occlusion_for_harness(true);
    let record = output.admission.set_policy_gates(0, None);
    session.set_output_gates(identity, record.gates, false)?;

    // Let start-up cost settle before measuring the steady state.
    pump(Duration::from_secs(3));
    let presents = |session: &VideoSession| {
        session
            .snapshot(true)
            .get("counters")
            .and_then(|c| c.num_field("presents"))
            .unwrap_or(0.0)
    };
    let before = sample_current().ok_or_else(|| Error::new("process sample"))?;
    let presents_before = presents(&session);
    let start = Instant::now();
    pump(Duration::from_secs(seconds));
    let elapsed = start.elapsed().as_secs_f64();
    let after = sample_current().ok_or_else(|| Error::new("process sample"))?;
    let snapshot = session.snapshot(true);
    println!(
        "fps={:.1} cpu_pct_one_core={:.2} private_mb={:.0}",
        (presents(&session) - presents_before) / elapsed,
        (after.cpu_100ns - before.cpu_100ns) as f64 / 100_000.0 / elapsed,
        after.private_bytes as f64 / 1_048_576.0
    );
    println!("{}", snapshot.dump());
    session.stop();
    Ok(())
}
