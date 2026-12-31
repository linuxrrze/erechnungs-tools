fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("Oberfläche nicht übersetzbar");
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/erechnung-gui.ico");
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("assets/erechnung-gui.ico")
            .set("ProductName", "E-Rechnungen")
            .set("FileDescription", "E-Rechnungen")
            .set("OriginalFilename", "erechnung-gui.exe")
            .set("LegalCopyright", "2026 Marcel Ritter, GPL-3.0");
        resource.compile_for("erechnung-gui").expect("Symbol nicht einbettbar");
    }
}
