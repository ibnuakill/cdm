fn main() {
    #[cfg(target_os = "windows")]
    {
        let ico = "assets/icon.ico";
        println!("cargo:rerun-if-changed={ico}");
        let mut res = winresource::WindowsResource::new();
        res.set_icon(ico);
        res.set("ProductName", "Central Download Manager");
        res.set("FileDescription", "Central Download Manager");
        res.set("ProductVersion", env!("CARGO_PKG_VERSION"));
        if let Err(e) = res.compile() {
            println!("cargo:warning=winresource gagal embed icon: {e}");
        }
    }
}
