// Menyematkan ikon + info versi ke .exe (Windows). Gagal diam-diam bila rc.exe tidak ada.
fn main() {
    println!("cargo:rerun-if-changed=build/icon.ico");
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        if std::path::Path::new("build/icon.ico").exists() {
            res.set_icon("build/icon.ico");
        }
        res.set("ProductName", "NeVa Agents");
        res.set("FileDescription", "NeVa Agents");
        let _ = res.compile();
    }
}
