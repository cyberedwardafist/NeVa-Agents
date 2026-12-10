//! Jendela desktop: WebView2 (Windows) lewat tao + wry, menggantikan Electron.
//! Semua pemanggilan API wry/tao dipusatkan di sini supaya mudah disesuaikan bila versinya berubah.

use std::path::PathBuf;

use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::{Window, WindowBuilder};
use wry::WebViewBuilder;

/// Perintah dari halaman web (mode Standby) ke jendela, lewat `window.ipc.postMessage(JSON)`:
///   {"cmd":"standby","on":true|false}        jendela berubah jadi "pulau" (Dynamic Island) / kembali normal
///   {"cmd":"island","w":212,"h":54}          ukuran pulau (piksel logis), menempel di tengah-atas layar
enum Cmd {
    Standby(bool),
    Island { w: f64, h: f64 },
    /// Paksa WebView2 mengikuti ukuran jendela (dikirim setelah jendela berganti ukuran/bingkai).
    Resync,
    /// Pasang ulang ukuran + posisi pulau. tao menjalankan set_maximized/set_decorations secara tertunda (diantrekan
    /// ke event loop), jadi "un-maximize" bisa jalan SESUDAH jendela dikecilkan dan mengembalikannya ke ukuran normal
    /// (jendela besar berlatar putih dengan pulau di tengah-atas). Dikirim beberapa kali setelah masuk Standby.
    Replace,
}

/// Ukuran pulau saat pertama muncul (piksel logis).
const ISLAND_W: f64 = 272.0; // = pil 240 + 2 x 16 (ruang transparan untuk lekukan "telinga")
const ISLAND_H: f64 = 44.0; // = pil 34 + 10 (ruang bayangan di bawah)
/// Jarak pulau dari tepi atas layar (piksel logis): 0 = menempel ke tepi atas, seperti notch.
const ISLAND_TOP: f64 = 0.0;

/// Samakan ukuran WebView2 dengan area klien jendela. wry hanya mengubah ukuran WebView2 saat WM_SIZE; kalau
/// bingkai jendela baru saja diganti (set_decorations) ukuran area klien yang terbaca bisa masih ukuran lama,
/// sehingga WebView2 tertinggal kecil/putih sementara jendela transparan sudah besar.
fn resync(webview: &wry::WebView, window: &Window) {
    let s = window.inner_size();
    if s.width == 0 || s.height == 0 {
        return;
    }
    let _ = webview.set_bounds(wry::Rect {
        position: wry::dpi::Position::Physical(wry::dpi::PhysicalPosition::new(0, 0)),
        size: wry::dpi::Size::Physical(wry::dpi::PhysicalSize::new(s.width, s.height)),
    });
}

#[cfg(windows)]
fn skip_taskbar(w: &Window, skip: bool) {
    use tao::platform::windows::WindowExtWindows;
    let _ = w.set_skip_taskbar(skip);
}
#[cfg(not(windows))]
fn skip_taskbar(_w: &Window, _skip: bool) {}

/// Kirim `cmd` beberapa kali dengan jeda (ms), dari thread terpisah, supaya jalan setelah antrean tao selesai.
fn later(proxy: &tao::event_loop::EventLoopProxy<Cmd>, delays: &'static [u64], cmd: fn() -> Cmd) {
    let p = proxy.clone();
    std::thread::spawn(move || {
        for ms in delays {
            std::thread::sleep(std::time::Duration::from_millis(*ms));
            let _ = p.send_event(cmd());
        }
    });
}

/// Letakkan jendela (lebar w, tinggi h logis) di tengah-atas monitor tempatnya berada.
fn island_place(window: &Window, w: f64, h: f64) {
    window.set_inner_size(LogicalSize::new(w, h));
    if let Some(m) = window.current_monitor().or_else(|| window.primary_monitor()) {
        let sf = m.scale_factor();
        let (mp, ms) = (m.position(), m.size());
        let (pw, ph) = ((w * sf).round() as i32, (h * sf).round() as i32);
        let x = mp.x as f64 + (ms.width as f64 - w * sf) / 2.0;
        let y = mp.y as f64 + ISLAND_TOP * sf;
        window.set_outer_position(PhysicalPosition::new(x.round() as i32, y.round() as i32));
        // tao mengubah ukuran lewat SetWindowPos *asinkron* (SWP_ASYNCWINDOWPOS) dan bisa tertimpa perubahan
        // bingkai/maximize yang diantrekan. Akibatnya jendela tetap 1280x840 (putih) dengan pil di tengahnya.
        // Paksa ukuran + posisi sekaligus, sinkron, lewat Win32.
        force_rect(window, x.round() as i32, y.round() as i32, pw, ph);
    }
}

/// Windows: set posisi + ukuran jendela sekaligus dan sinkron (tanpa bingkai, jadi ukuran luar = ukuran klien).
#[cfg(windows)]
fn force_rect(w: &Window, x: i32, y: i32, wd: i32, ht: i32) {
    use tao::platform::windows::WindowExtWindows;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, ShowWindow, SW_RESTORE, SWP_NOACTIVATE, SWP_NOZORDER,
    };
    let hwnd = w.hwnd() as _;
    unsafe {
        ShowWindow(hwnd, SW_RESTORE);
        SetWindowPos(hwnd, std::ptr::null_mut(), x, y, wd, ht, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}
#[cfg(not(windows))]
fn force_rect(_w: &Window, _x: i32, _y: i32, _wd: i32, _ht: i32) {}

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
    let event_loop = EventLoopBuilder::<Cmd>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let resync_proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title("NeVa Agents")
        // Transparan agar pulau Standby bisa berujung bulat; halaman normal tetap menggambar latar penuh.
        .with_transparent(true)
        .with_inner_size(LogicalSize::new(1280.0, 840.0))
        .with_min_inner_size(LogicalSize::new(900.0, 600.0))
        .build(&event_loop)
        .expect("tidak bisa membuat jendela");

    let prefix = format!("http://127.0.0.1:{port}");
    set_webview_data_dir();

    let webview = WebViewBuilder::new(&window)
        .with_transparent(true)
        .with_url(&url)
        .with_ipc_handler(move |req: wry::http::Request<String>| {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(req.body()) else { return };
            match v.get("cmd").and_then(|c| c.as_str()) {
                Some("standby") => {
                    let _ = proxy.send_event(Cmd::Standby(v.get("on").and_then(|b| b.as_bool()).unwrap_or(false)));
                }
                Some("island") => {
                    let w = v.get("w").and_then(|n| n.as_f64()).unwrap_or(ISLAND_W).clamp(80.0, 900.0);
                    let h = v.get("h").and_then(|n| n.as_f64()).unwrap_or(ISLAND_H).clamp(30.0, 900.0);
                    let _ = proxy.send_event(Cmd::Island { w, h });
                }
                _ => {}
            }
        })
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

    // Keadaan jendela sebelum jadi pulau, supaya bisa dipulihkan persis (posisi, ukuran, maksimal).
    let mut saved: Option<(PhysicalPosition<i32>, PhysicalSize<u32>, bool)> = None;
    let mut island = false;
    // Ukuran pulau terakhir yang diminta halaman (logis), dipakai saat pasang ulang.
    let mut isl_size = (ISLAND_W, ISLAND_H);

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                on_close(); // hentikan llama-server dan server MCP sebelum keluar
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(Cmd::Standby(true)) if !island => {
                island = true;
                saved = Some((
                    window.outer_position().unwrap_or(PhysicalPosition::new(80, 60)),
                    window.inner_size(),
                    window.is_maximized(),
                ));
                // Tertutup: tanpa bingkai, tanpa tombol di taskbar, selalu di atas, ukuran pil kecil di tengah-atas layar.
                window.set_maximized(false);
                window.set_min_inner_size(None::<LogicalSize<f64>>);
                window.set_decorations(false);
                window.set_resizable(false);
                skip_taskbar(&window, true);
                window.set_always_on_top(true);
                // Latar WebView2 benar-benar transparan, supaya bagian di luar pulau tidak tampil putih.
                let _ = webview.set_background_color((0, 0, 0, 0));
                isl_size = (ISLAND_W, ISLAND_H);
                island_place(&window, isl_size.0, isl_size.1);
                resync(&webview, &window);
                // Antrean tao (un-maximize, ganti bingkai) bisa membesarkan jendela lagi: pasang ulang pulau sesudahnya.
                later(&resync_proxy, &[40, 150, 400, 900], || Cmd::Replace);
            }
            Event::UserEvent(Cmd::Replace) if island => {
                if window.is_maximized() {
                    window.set_maximized(false);
                }
                island_place(&window, isl_size.0, isl_size.1);
                resync(&webview, &window);
            }
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => resync(&webview, &window),
            Event::UserEvent(Cmd::Resync) => resync(&webview, &window),
            Event::UserEvent(Cmd::Standby(false)) if island => {
                island = false;
                window.set_always_on_top(false);
                skip_taskbar(&window, false);
                window.set_decorations(true);
                window.set_resizable(true);
                window.set_min_inner_size(Some(LogicalSize::new(900.0, 600.0)));
                if let Some((pos, size, maximized)) = saved.take() {
                    if maximized {
                        // Jangan set ukuran lagi: ukuran yang tersimpan = ukuran saat maksimal.
                        window.set_maximized(true);
                    } else {
                        window.set_inner_size(size);
                        window.set_outer_position(pos);
                    }
                }
                resync(&webview, &window);
                // Windows menerapkan bingkai/ukuran secara bertahap; sinkronkan ulang beberapa kali setelahnya.
                later(&resync_proxy, &[60, 200, 500, 1000], || Cmd::Resync);
                window.set_focus();
            }
            Event::UserEvent(Cmd::Island { w, h }) if island => {
                isl_size = (w, h);
                island_place(&window, w, h);
            }
            _ => {}
        }
    });
}
