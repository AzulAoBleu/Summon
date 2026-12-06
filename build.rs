fn main() {
    // Embed the app icon into the .exe (only when building on Windows).
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Summon");
        res.set("FileDescription", "Summon hotkey launcher");
        if let Err(e) = res.compile() {
            println!("cargo:warning=could not embed icon: {e}");
        }
    }
}
