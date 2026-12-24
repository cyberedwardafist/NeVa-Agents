//! Jendela desktop: WebView2 (Windows) lewat tao + wry, menggantikan Electron.
//! Semua pemanggilan API wry/tao dipusatkan di sini supaya mudah disesuaikan bila versinya berubah.

use std::path::PathBuf;

use tao::dpi::LogicalSize;
#[cfg(not(windows))]
use tao::dpi::{PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder};
use tao::monitor::MonitorHandle;
use tao::window::{Window, WindowBuilder};
use wry::WebViewBuilder;

/// Perintah dari halaman web (mode Standby) ke jendela, lewat `window.ipc.postMessage(JSON)`:
///   {"cmd":"standby","on":true|false}        pindah ke jendela pulau (Dynamic Island) / kembali ke jendela utama
///   {"cmd":"island","w":272,"h":44}          ukuran pulau (piksel logis), menempel di tengah-atas layar
///
/// Pulau adalah jendela TERPISAH (seperti jendela widget di Tauri). Jendela utama tidak diubah bentuknya,
/// hanya disembunyikan, sehingga ikut hilang dari taskbar. WebView-nya dipindahkan (reparent) ke jendela pulau,
/// jadi percakapan dan mikrofon tetap jalan tanpa memuat ulang halaman.
enum Cmd {
    Standby(bool),
    Island { w: f64, h: f64 },
    /// Sub-jendela repo (boleh banyak); isinya kata pencarian repo.
    Repo(String),
}

/// Ukuran pulau saat pertama muncul (piksel logis).
const ISLAND_W: f64 = 272.0; // = pil 240 + 2 x 16 (ruang transparan untuk lekukan "telinga")
const ISLAND_H: f64 = 44.0; // = pil 34 + 10 (ruang bayangan di bawah)
/// Jarak pulau dari tepi atas layar (piksel logis): 0 = menempel ke tepi atas, seperti notch.
const ISLAND_TOP: f64 = 0.0;

/// Samakan ukuran WebView2 dengan area klien jendela tempatnya berada.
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

/// Persegi pulau (x, y, lebar, tinggi; piksel fisik) di tengah-atas monitor `m`.
fn island_rect(m: &MonitorHandle, w: f64, h: f64) -> (i32, i32, i32, i32) {
    let sf = m.scale_factor();
    let (mp, ms) = (m.position(), m.size());
    let (pw, ph) = ((w * sf).round() as i32, (h * sf).round() as i32);
    let x = mp.x + (ms.width as i32 - pw) / 2;
    let y = mp.y + (ISLAND_TOP * sf).round() as i32;
    (x, y, pw, ph)
}

/// Windows: penjaga jendela pulau. tao selalu memasang kembali WS_CAPTION setiap kali mengubah jendela, sehingga
/// Windows menggambar title bar di belakang pulau. Subclass ini memaksa gaya popup dan menolak semua gambar non-klien.
#[cfg(windows)]
unsafe extern "system" fn island_guard(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
    _id: usize,
    _data: usize,
) -> isize {
    use windows_sys::Win32::UI::Shell::DefSubclassProc;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, STYLESTRUCT, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCPAINT, WM_STYLECHANGING,
        WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
    };
    match msg {
        WM_NCCALCSIZE => 0, // area klien = seluruh jendela
        WM_NCPAINT => 0,
        WM_NCACTIVATE => 1,
        0x00AE | 0x00AF => 0, // pesan gambar title bar milik tema Windows (tidak terdokumentasi)
        WM_STYLECHANGING => {
            let st = &mut *(lparam as *mut STYLESTRUCT);
            if wparam as i32 == GWL_STYLE {
                st.styleNew = (st.styleNew & WS_VISIBLE) | WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
            } else if wparam as i32 == GWL_EXSTYLE {
                st.styleNew = WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
            }
            0
        }
        _ => DefSubclassProc(hwnd, msg, wparam, lparam),
    }
}

/// Windows: potong jendela persis mengikuti bentuk pulau (pil + dua "telinga"), supaya tidak ada apa pun
/// yang bisa tampil di sekitarnya. Ukuran dalam piksel logis, harus sama dengan `web/css/voice.css`.
#[cfg(windows)]
unsafe fn island_shape(hwnd: windows_sys::Win32::Foundation::HWND, w: f64, h: f64, sf: f64) {
    use windows_sys::Win32::Graphics::Gdi::{
        CombineRgn, CreateEllipticRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, SetWindowRgn, RGN_DIFF, RGN_OR,
    };
    const PADX: f64 = 16.0;
    const PADB: f64 = 10.0;
    const EAR: f64 = 14.0;
    let px = |v: f64| (v * sf).round() as i32;
    let radius = if h - PADB > 100.0 { 30.0 } else { 18.0 };
    // Lebih lebar 2 px dari pil supaya garis penanda "layar dibagikan" tidak terpotong.
    let (left, right, bottom) = (px(PADX - 2.0), px(w - PADX + 2.0), px(h - PADB + 2.0));
    let shape = CreateRoundRectRgn(left, 0, right + 1, bottom + 1, px(radius * 2.0), px(radius * 2.0));
    // Bagian atas rata dengan tepi layar.
    let top = CreateRectRgn(left, 0, right, bottom - px(radius));
    CombineRgn(shape, shape, top, RGN_OR);
    DeleteObject(top as _);
    let e = px(EAR);
    for (x0, cx) in [(px(PADX) - e, px(PADX) - e), (px(w - PADX), px(w - PADX) + e)] {
        let ear = CreateRectRgn(x0, 0, x0 + e, e);
        let hole = CreateEllipticRgn(cx - e, 0, cx + e, 2 * e);
        CombineRgn(ear, ear, hole, RGN_DIFF);
        CombineRgn(shape, shape, ear, RGN_OR);
        DeleteObject(ear as _);
        DeleteObject(hole as _);
    }
    SetWindowRgn(hwnd, shape, 1); // region menjadi milik Windows, jangan dihapus
}

/// Windows: jadikan jendela pulau popup polos (tanpa judul, bingkai, bayangan, sudut bulat DWM),
/// tidak punya tombol taskbar / Alt+Tab, selalu di atas, lalu pasang posisi + ukurannya sekaligus.
#[cfg(windows)]
fn island_apply(w: &Window, m: &MonitorHandle, size: (f64, f64)) {
    let (x, y, wd, ht) = island_rect(m, size.0, size.1);
    use tao::platform::windows::WindowExtWindows;
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_SHOWWINDOW, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
    };
    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    const DWMWA_BORDER_COLOR: u32 = 34;
    let hwnd = w.hwnd() as _;
    let corner: u32 = 1; // jangan dibulatkan (sudut diatur CSS)
    let border: u32 = 0xFFFF_FFFE; // tanpa garis tepi
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS) as isize as _);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (WS_EX_TOOLWINDOW | WS_EX_TOPMOST) as isize as _);
        // Atribut ini hanya dikenal Windows 11; di Windows 10 gagal tanpa efek.
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as _, &corner as *const u32 as *const _, 4);
        DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR as _, &border as *const u32 as *const _, 4);
        SetWindowPos(hwnd, HWND_TOPMOST, x, y, wd, ht, SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        island_shape(hwnd, size.0, size.1, m.scale_factor());
    }
}
#[cfg(not(windows))]
fn island_apply(w: &Window, m: &MonitorHandle, size: (f64, f64)) {
    let (x, y, wd, ht) = island_rect(m, size.0, size.1);
    w.set_inner_size(PhysicalSize::new(wd as u32, ht as u32));
    w.set_outer_position(PhysicalPosition::new(x, y));
}

/// Jendela pulau: dibuat sekali di awal dalam keadaan tersembunyi.
fn build_island(target: &EventLoop<Cmd>) -> Window {
    let b = WindowBuilder::new()
        .with_title("")
        .with_decorations(false)
        .with_resizable(false)
        .with_transparent(true)
        .with_always_on_top(true)
        .with_visible(false)
        .with_inner_size(LogicalSize::new(ISLAND_W, ISLAND_H));
    #[cfg(windows)]
    let b = {
        use tao::platform::windows::WindowBuilderExtWindows;
        b.with_skip_taskbar(true).with_undecorated_shadow(false)
    };
    let window = b.build(target).expect("tidak bisa membuat jendela Standby");
    #[cfg(windows)]
    {
        use tao::platform::windows::WindowExtWindows;
        use windows_sys::Win32::UI::Shell::SetWindowSubclass;
        // Dipasang setelah subclass milik tao, jadi dipanggil lebih dulu.
        unsafe { SetWindowSubclass(window.hwnd() as _, Some(island_guard), 0x4E65_5661, 0) };
    }
    window
}

/// Pindahkan WebView ke jendela lain. Di luar Windows tidak didukung (pulau tetap di dalam halaman).
#[cfg(windows)]
fn move_webview(webview: &wry::WebView, to: &Window) -> bool {
    use tao::platform::windows::WindowExtWindows;
    use wry::WebViewExtWindows;
    webview.reparent(to.hwnd() as _).is_ok()
}
#[cfg(not(windows))]
fn move_webview(_webview: &wry::WebView, _to: &Window) -> bool {
    false
}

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
    let window = WindowBuilder::new()
        .with_title("NeVa Agents")
        .with_inner_size(LogicalSize::new(1280.0, 840.0))
        .with_min_inner_size(LogicalSize::new(900.0, 600.0))
        .build(&event_loop)
        .expect("tidak bisa membuat jendela");
    let island_win = build_island(&event_loop);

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
                Some("repo") => {
                    // Hanya huruf, angka, titik, garis: aman ditempel ke alamat.
                    let q: String = v.get("q").and_then(|s| s.as_str()).unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c)).take(80).collect();
                    let _ = proxy.send_event(Cmd::Repo(q));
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

    let mut island = false;
    let mut subs: Vec<(Window, wry::WebView)> = Vec::new();
    let sub_base = format!("http://127.0.0.1:{port}");
    // Ukuran pulau terakhir yang diminta halaman (logis).
    let mut isl_size = (ISLAND_W, ISLAND_H);
    // Monitor tempat pulau dipasang: monitor jendela utama saat masuk Standby.
    let mut monitor: Option<MonitorHandle> = None;

    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            // Menutup sub-jendela hanya menutup jendela itu, bukan NeVa.
            Event::WindowEvent { window_id, event: WindowEvent::CloseRequested, .. } if subs.iter().any(|s| s.0.id() == window_id) => {
                subs.retain(|s| s.0.id() != window_id);
            }
            Event::WindowEvent { window_id, event: WindowEvent::Resized(_), .. } if subs.iter().any(|s| s.0.id() == window_id) => {
                if let Some((w, v)) = subs.iter().find(|s| s.0.id() == window_id) {
                    resync(v, w);
                }
            }
            Event::UserEvent(Cmd::Repo(q)) if subs.len() < 6 => {
                let step = 32.0 * subs.len() as f64;
                let b = WindowBuilder::new()
                    .with_title("Repo — NeVa")
                    .with_inner_size(LogicalSize::new(520.0, 620.0))
                    .with_position(tao::dpi::LogicalPosition::new(80.0 + step, 80.0 + step))
                    .with_minimizable(false) // tanpa tombol taskbar, jendela yang diperkecil akan hilang
                    .with_always_on_top(true);
                #[cfg(windows)]
                let b = {
                    use tao::platform::windows::WindowBuilderExtWindows;
                    b.with_skip_taskbar(true)
                };
                if let Ok(w) = b.build(target) {
                    let base = sub_base.clone();
                    let made = WebViewBuilder::new(&w)
                        .with_url(&format!("{sub_base}/subrepo.html?q={q}"))
                        .with_navigation_handler(move |u: String| u.starts_with(&base))
                        .build();
                    if let Ok(v) = made {
                        resync(&v, &w);
                        subs.push((w, v));
                    }
                }
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                on_close(); // hentikan llama-server dan server MCP sebelum keluar
                *control_flow = ControlFlow::Exit;
            }
            Event::WindowEvent { window_id, event: WindowEvent::Resized(_), .. } => {
                let host = if island { &island_win } else { &window };
                if window_id == host.id() {
                    resync(&webview, host);
                }
            }
            Event::UserEvent(Cmd::Standby(true)) if !island => {
                monitor = window.current_monitor().or_else(|| window.primary_monitor());
                if let Some(m) = &monitor {
                    if move_webview(&webview, &island_win) {
                        island = true;
                        // Latar WebView2 transparan, supaya di luar pulau tembus ke desktop.
                        let _ = webview.set_background_color((0, 0, 0, 0));
                        island_win.set_visible(true);
                        island_apply(&island_win, m, isl_size);
                        resync(&webview, &island_win);
                        // Disembunyikan, bukan diubah: tombol taskbar hilang, posisi/ukuran/maksimal tetap.
                        window.set_visible(false);
                    }
                }
            }
            Event::UserEvent(Cmd::Standby(false)) if island => {
                if move_webview(&webview, &window) {
                    island = false;
                    window.set_visible(true);
                    island_win.set_visible(false);
                    resync(&webview, &window);
                    window.set_focus();
                    let _ = webview.focus();
                }
            }
            // Ukuran selalu dicatat: halaman bisa mengirimnya sebelum perintah "standby".
            Event::UserEvent(Cmd::Island { w, h }) => {
                isl_size = (w, h);
                if let (true, Some(m)) = (island, &monitor) {
                    island_apply(&island_win, m, (w, h));
                    resync(&webview, &island_win);
                }
            }
            _ => {}
        }
    });
}
