//! Jendela desktop: WebView2 (Windows) lewat tao + wry, menggantikan Electron.
//! Semua pemanggilan API wry/tao dipusatkan di sini supaya mudah disesuaikan bila versinya berubah.

use std::path::PathBuf;

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

/// Folder data WebView2 (cache, cookie, sesi). Ikut lokasi pilihan pengguna, bukan AppData di drive C.
/// Diatur lewat variabel lingkungan resmi WebView2 supaya tidak bergantung pada API wry yang berubah-ubah.
fn set_webview_data_dir() {
    let loc = crate::home::resolve_locations();
    let dir: PathBuf = match (&loc.configured, &loc.root) {
        (true, Some(root)) => root.join("app").join("webview"),
        _ => loc.app_root.join(".neva-boot").join("webview"),
    };
    let _ = std::fs::create_dir_all(&dir);
    std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &dir);
    // WebView2 "Fixed Version" di dalam folder aplikasi (opsional): bila ada, runtime tidak lagi memakai
    // komponen sistem di drive C. Taruh isi paket Fixed Version di `<folder aplikasi>\webview2-runtime`.
    let rt = loc.app_root.join("webview2-runtime");
    let has = |d: &std::path::Path| d.join("msedgewebview2.exe").exists();
    let found = if has(&rt) {
        Some(rt)
    } else {
        std::fs::read_dir(&rt).ok().and_then(|it| it.flatten().map(|e| e.path()).find(|p| p.is_dir() && has(p)))
    };
    if let Some(f) = found {
        std::env::set_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", f);
    }
}

pub fn run(url: String, port: u16, on_close: impl Fn() + 'static) -> ! {
    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("NeVa Agents")
        .with_inner_size(LogicalSize::new(1280.0, 840.0))
        .with_min_inner_size(LogicalSize::new(900.0, 600.0))
        .build(&event_loop)
        .expect("tidak bisa membuat jendela");

    let prefix = format!("http://127.0.0.1:{port}");
    set_webview_data_dir();

    let _webview = WebViewBuilder::new(&window)
        .with_url(&url)
        // Tautan ke luar dibuka di peramban bawaan, bukan di jendela NeVa.
        .with_new_window_req_handler(|u: String| {
            let _ = open::that(u);
            false
        })
        .with_navigation_handler(move |u: String| {
            if u.starts_with(&prefix) {
                true
            } else {
                let _ = open::that(u);
                false
            }
        })
        .build()
        .expect("tidak bisa membuat WebView (WebView2 Runtime terpasang?)");

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
            on_close(); // hentikan llama-server dan server MCP sebelum keluar
            *control_flow = ControlFlow::Exit;
        }
    });
}
